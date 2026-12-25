use super::element::EditorElement;
use super::*;
use gpui::{
    CursorStyle, IntoElement, KeyBinding, KeyDownEvent, Modifiers, ModifiersChangedEvent,
    MouseButton, actions, div,
};

actions!(
    diana_editor,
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
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        DeleteWordBackward,
        DeleteWordForward,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DocStart,
        DocEnd,
        SelectDocStart,
        SelectDocEnd,
        PageUp,
        PageDown,
        SelectPageUp,
        SelectPageDown,
        SelectAll,
        ExpandSelection,
        ShrinkSelection,
        Enter,
        Tab,
        OutdentLine,
        Escape,
        Copy,
        Cut,
        Paste,
        PastePlain,
        Undo,
        Redo,
        MoveBlockUp,
        MoveBlockDown,
        FormatBold,
        FormatItalic,
        FormatStrike,
        FormatHighlight,
        FormatCode,
        FormatLink,
        FormatSpacing,
    ]
);

pub(super) const CONTEXT: &str = "DianaEditor";

/// A key binding string for `keys` with the platform's command key in front (Cmd on macOS,
/// Ctrl elsewhere); gpui 0.3 no longer has a `secondary` modifier in keystroke strings.
macro_rules! command {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $keys)
        } else {
            concat!("ctrl-", $keys)
        }
    };
}

/// Registers the editor's key bindings and the default preferences.
pub fn init(cx: &mut App) {
    if !cx.has_global::<CaretBlink>() {
        cx.set_global(CaretBlink(true));
    }
    if !cx.has_global::<SmoothCaret>() {
        cx.set_global(SmoothCaret(true));
    }
    if !cx.has_global::<AutoSpace>() {
        cx.set_global(AutoSpace(true));
    }
    if !cx.has_global::<TypewriterMode>() {
        cx.set_global(TypewriterMode(false));
    }
    if !cx.has_global::<TypewriterDim>() {
        cx.set_global(TypewriterDim::default());
    }
    if !cx.has_global::<OutlineScroll>() {
        cx.set_global(OutlineScroll::default());
    }
    if !cx.has_global::<BlockAnim>() {
        cx.set_global(BlockAnim(BlockAnimStyle::default()));
    }
    if !cx.has_global::<QuickInsert>() {
        cx.set_global(QuickInsert::default());
    }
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
        KeyBinding::new(command!("left"), WordLeft, c),
        KeyBinding::new(command!("right"), WordRight, c),
        KeyBinding::new(command!("shift-left"), SelectWordLeft, c),
        KeyBinding::new(command!("shift-right"), SelectWordRight, c),
        KeyBinding::new(command!("backspace"), DeleteWordBackward, c),
        KeyBinding::new(command!("delete"), DeleteWordForward, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("shift-home", SelectHome, c),
        KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new(command!("home"), DocStart, c),
        KeyBinding::new(command!("end"), DocEnd, c),
        KeyBinding::new(command!("shift-home"), SelectDocStart, c),
        KeyBinding::new(command!("shift-end"), SelectDocEnd, c),
        KeyBinding::new("pageup", PageUp, c),
        KeyBinding::new("pagedown", PageDown, c),
        KeyBinding::new("shift-pageup", SelectPageUp, c),
        KeyBinding::new("shift-pagedown", SelectPageDown, c),
        KeyBinding::new(command!("a"), SelectAll, c),
        KeyBinding::new("alt-shift-right", ExpandSelection, c),
        KeyBinding::new("alt-shift-left", ShrinkSelection, c),
        KeyBinding::new("enter", Enter, c),
        KeyBinding::new("tab", Tab, c),
        KeyBinding::new("shift-tab", OutdentLine, c),
        KeyBinding::new("escape", Escape, c),
        KeyBinding::new("alt-up", MoveBlockUp, c),
        KeyBinding::new("alt-down", MoveBlockDown, c),
        KeyBinding::new(command!("c"), Copy, c),
        KeyBinding::new(command!("x"), Cut, c),
        KeyBinding::new(command!("v"), Paste, c),
        KeyBinding::new(command!("shift-v"), PastePlain, c),
        KeyBinding::new(command!("z"), Undo, c),
        KeyBinding::new(command!("y"), Redo, c),
        KeyBinding::new(command!("shift-z"), Redo, c),
        KeyBinding::new(command!("b"), FormatBold, c),
        KeyBinding::new(command!("i"), FormatItalic, c),
        KeyBinding::new(command!("shift-x"), FormatStrike, c),
        KeyBinding::new(command!("shift-h"), FormatHighlight, c),
        KeyBinding::new(command!("e"), FormatCode, c),
        KeyBinding::new(command!("k"), FormatLink, c),
        KeyBinding::new("alt-shift-f", FormatSpacing, c),
    ]);
}

/// Maximum time between the first and second solo Ctrl tap releases to trigger block selection.
const DOUBLE_CTRL_WINDOW: Duration = Duration::from_millis(320);
/// Maximum hold duration for a single Ctrl press to count as a tap.
const DOUBLE_CTRL_MAX_HOLD: Duration = Duration::from_millis(260);

/// Detects a clean double-tap of the `Ctrl` key without firing on `Ctrl+<key>`, `Ctrl+<mod>`,
/// `Ctrl+Click`, or long holds.
#[derive(Default)]
pub(super) struct CtrlDoubleTap {
    down_at: Option<Instant>,
    first_tap_at: Option<Instant>,
    tainted: bool,
}

impl CtrlDoubleTap {
    pub(super) fn on_modifiers(&mut self, modifiers: Modifiers, now: Instant) -> bool {
        let other = modifiers.alt || modifiers.shift || modifiers.platform || modifiers.function;
        if other {
            self.down_at = None;
            self.first_tap_at = None;
            self.tainted = modifiers.control;
            return false;
        }
        if modifiers.control {
            if self.down_at.is_none() && !self.tainted {
                self.down_at = Some(now);
            }
            return false;
        }
        // Ctrl was just released.
        let triggered = if let Some(pressed_at) = self.down_at.take()
            && !self.tainted
            && now.duration_since(pressed_at) <= DOUBLE_CTRL_MAX_HOLD
        {
            if let Some(first) = self.first_tap_at.take()
                && now.duration_since(first) <= DOUBLE_CTRL_WINDOW
            {
                true
            } else {
                self.first_tap_at = Some(now);
                false
            }
        } else {
            self.first_tap_at = None;
            false
        };
        self.tainted = false;
        triggered
    }

    pub(super) fn cancel(&mut self, ctrl_down: bool) {
        self.down_at = None;
        self.first_tap_at = None;
        self.tainted = ctrl_down;
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.live && !self.conflicts.is_empty() {
            return self.review(cx);
        }
        self.queue_diagrams(cx);
        self.queue_card_metadata(cx);
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .min_h(px(240.0))
            .pl(px(if self.live {
                BlockMetrics::HANDLE_WIDTH
            } else {
                0.0
            }))
            .on_action(cx.listener(|t, _: &MoveBlockUp, _, cx| t.move_block_by(-1, cx)))
            .on_action(cx.listener(|t, _: &MoveBlockDown, _, cx| t.move_block_by(1, cx)))
            .capture_key_down(cx.listener(|t, e: &KeyDownEvent, _, _| {
                if e.keystroke.key != "control" {
                    t.ctrl_tap.cancel(e.keystroke.modifiers.control);
                }
            }))
            .on_modifiers_changed(cx.listener(|t, e: &ModifiersChangedEvent, _, cx| {
                if t.ctrl_tap.on_modifiers(e.modifiers, Instant::now()) {
                    t.select_current_block(cx);
                }
            }))
            .on_action(cx.listener(|t, _: &Backspace, _, cx| {
                let min = t.visible_start();
                let sel = t.doc.selection();
                if min > 0 && sel.is_empty() && sel.head <= min {
                    return;
                }
                let before = t.version();
                if !t.try_delete_pair(true, cx)
                    && !t.table_backspace(cx)
                    && !t.delete_in_callout_title(motion::prev_grapheme, true, cx)
                    && !t.backspace_empty_code_block(cx)
                    && !t.backspace_list_or_code(cx)
                    && !t.backspace_quote_prefix(cx)
                    && !t.delete_picture(cx)
                    && !t.delete_selected_card(cx)
                {
                    let pending_delete = (!sel.is_empty())
                        .then(|| {
                            let r = sel.range();
                            let selected = &t.doc.text()[r.clone()];
                            selected.contains('\n').then(|| {
                                let keep_empty = !selected.ends_with('\n');
                                t.capture_block_delete_range(r.start, r.end, keep_empty, cx)
                            })
                        })
                        .flatten()
                        .flatten();
                    t.edit(cx, |d, n| d.backspace(n));
                    if t.version() != before {
                        t.install_block_delete(pending_delete);
                    }
                }
                if t.version() != before {
                    cx.emit(EditorEvent::TypeSound(TypeSoundKind::Backspace));
                }
            }))
            .on_action(cx.listener(|t, _: &Delete, _, cx| {
                let sel = t.doc.selection();
                let before = t.version();
                if !t.try_delete_pair(false, cx)
                    && !t.delete_in_callout_title(motion::next_grapheme, false, cx)
                    && !t.delete_picture(cx)
                    && !t.delete_selected_card(cx)
                {
                    let pending_delete = (!sel.is_empty())
                        .then(|| {
                            let r = sel.range();
                            let selected = &t.doc.text()[r.clone()];
                            selected.contains('\n').then(|| {
                                let keep_empty = !selected.ends_with('\n');
                                t.capture_block_delete_range(r.start, r.end, keep_empty, cx)
                            })
                        })
                        .flatten()
                        .flatten();
                    t.edit(cx, |d, n| d.delete_forward(n));
                    if t.version() != before {
                        t.install_block_delete(pending_delete);
                    }
                }
                if t.version() != before {
                    cx.emit(EditorEvent::TypeSound(TypeSoundKind::Backspace));
                }
            }))
            .on_action(cx.listener(|t, _: &DeleteWordBackward, _, cx| {
                let min = t.visible_start();
                let sel = t.doc.selection();
                if min > 0 && sel.is_empty() && sel.head <= min {
                    return;
                }
                let before = t.version();
                if !t.delete_in_callout_title(motion::prev_word, false, cx) {
                    t.edit(cx, |d, n| d.delete_word_backward(n));
                    t.clamp_selection_to_visible();
                }
                if t.version() != before {
                    cx.emit(EditorEvent::TypeSound(TypeSoundKind::Backspace));
                }
            }))
            .on_action(cx.listener(|t, _: &DeleteWordForward, _, cx| {
                let before = t.version();
                if !t.delete_in_callout_title(motion::next_word, false, cx) {
                    t.edit(cx, |d, n| d.delete_word_forward(n));
                }
                if t.version() != before {
                    cx.emit(EditorEvent::TypeSound(TypeSoundKind::Backspace));
                }
            }))
            .on_action(cx.listener(|t, _: &Enter, _, cx| {
                if t.block_menu_key(BlockMenuKey::Accept, cx)
                    || t.slash_key(SlashKey::Accept, cx)
                    || t.link_suggest_key(SlashKey::Accept, cx)
                    || t.quick_insert_key(SlashKey::Accept, cx)
                {
                    return;
                }
                if t.enter_callout_body(cx) {
                    cx.emit(EditorEvent::TypeSound(TypeSoundKind::Enter));
                    return;
                }
                // Enter on a picture or selected link card opens the next line
                if t.open_line_below_picture() || t.open_line_below_card() {
                    t.changed(cx);
                } else if !t.table_enter(cx) {
                    let auto_space = t.live
                        && t.marked_range.is_none()
                        && cx.try_global::<AutoSpace>().is_none_or(|a| a.0);
                    t.auto_space_line = None;
                    t.edit(cx, |d, n| d.enter_with_spacing(n, auto_space));
                }
                cx.emit(EditorEvent::TypeSound(TypeSoundKind::Enter));
            }))
            .on_action(cx.listener(|t, _: &Escape, _, cx| {
                // without a menu Escape is not ours: let the window handle it
                if !t.cancel_block_drag(cx)
                    && !t.block_menu_key(BlockMenuKey::Close, cx)
                    && !t.slash_key(SlashKey::Close, cx)
                    && !t.link_suggest_key(SlashKey::Close, cx)
                    && !t.quick_insert_key(SlashKey::Close, cx)
                {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|t, _: &Tab, _, cx| t.tab(cx)))
            .on_action(cx.listener(|t, _: &OutdentLine, _, cx| t.outdent(cx)))
            .on_action(cx.listener(|t, _: &Left, _, cx| {
                if !t.block_menu_key(BlockMenuKey::Left, cx) {
                    t.step(false, false, cx);
                }
            }))
            .on_action(cx.listener(|t, _: &Right, _, cx| {
                if !t.block_menu_key(BlockMenuKey::Right, cx) {
                    t.step(true, false, cx);
                }
            }))
            .on_action(cx.listener(|t, _: &SelectLeft, _, cx| t.step(false, true, cx)))
            .on_action(cx.listener(|t, _: &SelectRight, _, cx| t.step(true, true, cx)))
            .on_action(
                cx.listener(|t, _: &WordLeft, _, cx| t.motion(cx, |d| d.move_word_left(false))),
            )
            .on_action(
                cx.listener(|t, _: &WordRight, _, cx| t.motion(cx, |d| d.move_word_right(false))),
            )
            .on_action(
                cx.listener(|t, _: &SelectWordLeft, _, cx| {
                    t.motion(cx, |d| d.move_word_left(true))
                }),
            )
            .on_action(cx.listener(|t, _: &SelectWordRight, _, cx| {
                t.motion(cx, |d| d.move_word_right(true))
            }))
            .on_action(
                cx.listener(|t, _: &DocStart, _, cx| t.motion(cx, |d| d.move_doc_start(false))),
            )
            .on_action(cx.listener(|t, _: &DocEnd, _, cx| t.motion(cx, |d| d.move_doc_end(false))))
            .on_action(
                cx.listener(|t, _: &SelectDocStart, _, cx| {
                    t.motion(cx, |d| d.move_doc_start(true))
                }),
            )
            .on_action(
                cx.listener(|t, _: &SelectDocEnd, _, cx| t.motion(cx, |d| d.move_doc_end(true))),
            )
            .on_action(cx.listener(|t, _: &SelectAll, _, cx| t.motion(cx, |d| d.select_all())))
            .on_action(cx.listener(|t, _: &ExpandSelection, _, cx| t.expand_selection(cx)))
            .on_action(cx.listener(|t, _: &ShrinkSelection, _, cx| t.shrink_selection(cx)))
            .on_action(cx.listener(|t, _: &Up, _, cx| {
                if !t.block_menu_key(BlockMenuKey::Up, cx)
                    && !t.slash_key(SlashKey::Up, cx)
                    && !t.link_suggest_key(SlashKey::Up, cx)
                    && !t.quick_insert_key(SlashKey::Up, cx)
                {
                    t.vertical(false, false, false, cx);
                }
            }))
            .on_action(cx.listener(|t, _: &Down, _, cx| {
                if !t.block_menu_key(BlockMenuKey::Down, cx)
                    && !t.slash_key(SlashKey::Down, cx)
                    && !t.link_suggest_key(SlashKey::Down, cx)
                    && !t.quick_insert_key(SlashKey::Down, cx)
                {
                    t.vertical(true, false, false, cx);
                }
            }))
            .on_action(cx.listener(|t, _: &SelectUp, _, cx| t.vertical(false, true, false, cx)))
            .on_action(cx.listener(|t, _: &SelectDown, _, cx| t.vertical(true, true, false, cx)))
            .on_action(cx.listener(|t, _: &PageUp, _, cx| t.vertical(false, false, true, cx)))
            .on_action(cx.listener(|t, _: &PageDown, _, cx| t.vertical(true, false, true, cx)))
            .on_action(cx.listener(|t, _: &SelectPageUp, _, cx| t.vertical(false, true, true, cx)))
            .on_action(cx.listener(|t, _: &SelectPageDown, _, cx| t.vertical(true, true, true, cx)))
            .on_action(cx.listener(|t, _: &Home, _, cx| t.row_edge(false, false, cx)))
            .on_action(cx.listener(|t, _: &End, _, cx| t.row_edge(true, false, cx)))
            .on_action(cx.listener(|t, _: &SelectHome, _, cx| t.row_edge(false, true, cx)))
            .on_action(cx.listener(|t, _: &SelectEnd, _, cx| t.row_edge(true, true, cx)))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::paste_plain))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(|t, _: &FormatBold, _, cx| t.apply_format(Format::Bold, cx)))
            .on_action(cx.listener(|t, _: &FormatItalic, _, cx| t.apply_format(Format::Italic, cx)))
            .on_action(cx.listener(|t, _: &FormatStrike, _, cx| t.apply_format(Format::Strike, cx)))
            .on_action(
                cx.listener(|t, _: &FormatHighlight, _, cx| t.apply_format(Format::Highlight, cx)),
            )
            .on_action(cx.listener(|t, _: &FormatCode, _, cx| t.apply_format(Format::Code, cx)))
            .on_action(cx.listener(|t, _: &FormatLink, _, cx| t.apply_format(Format::Link, cx)))
            .on_action(cx.listener(|t, _: &FormatSpacing, _, cx| {
                t.format_spacing(cx);
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(EditorElement {
                editor: cx.entity(),
            })
            .into_any_element()
    }
}
