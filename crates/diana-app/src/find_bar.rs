//! Floating in-note find bar: searches the open editor's text, highlights every match, and
//! steps between them.

use std::ops::Range;

use diana_core::search::find_in_text;
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Subscription, Window, div,
    prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
};

use crate::editor::Editor;

/// What the find bar reports to the workspace.
pub enum FindBarEvent {
    /// The bar asked to be closed (Escape or close button).
    Closed,
}

pub struct FindBar {
    editor: Entity<Editor>,
    pub(crate) input: Entity<InputState>,
    case_sensitive: bool,
    pub(crate) matches: Vec<Range<usize>>,
    pub(crate) current: Option<usize>,
    focus: FocusHandle,
    _sub: Subscription,
}

impl EventEmitter<FindBarEvent> for FindBar {}

impl Focusable for FindBar {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FindBar {
    pub fn new(
        editor: Entity<Editor>,
        initial_query: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Find in note");
            if let Some(q) = initial_query
                && !q.is_empty()
            {
                state.set_value(q, window, cx);
            }
            state
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.refresh(true, cx),
            InputEvent::PressEnter { .. } => this.next(cx),
            _ => {}
        });
        let mut bar = Self {
            editor,
            input,
            case_sensitive: false,
            matches: Vec::new(),
            current: None,
            focus: cx.focus_handle(),
            _sub: sub,
        };
        if initial_query.is_some_and(|q| !q.is_empty()) {
            bar.refresh(true, cx);
        }
        bar
    }

    /// Focuses the search input (used when pressing Ctrl/Cmd+F while the bar is already open).
    pub fn focus_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Switches the target editor (when the user opens another note while the bar is open).
    pub fn set_editor(&mut self, editor: Entity<Editor>, cx: &mut Context<Self>) {
        self.editor = editor;
        self.refresh(false, cx);
    }

    /// Recomputes matches against the editor's current text. When `jump` is true, selects and
    /// scrolls to the active match.
    pub fn refresh(&mut self, jump: bool, cx: &mut Context<Self>) {
        let query = self.input.read(cx).value().to_string();
        let (matches, cursor) = {
            let ed = self.editor.read(cx);
            let matches = find_in_text(ed.doc.text(), &query, self.case_sensitive);
            let cursor = ed.doc.selection().range().start;
            (matches, cursor)
        };
        self.current = if matches.is_empty() {
            None
        } else {
            Some(matches.iter().position(|r| r.start >= cursor).unwrap_or(0))
        };
        self.matches = matches;
        self.apply_to_editor(jump, cx);
        cx.notify();
    }

    /// Jumps to the next match, wrapping around to the first.
    pub fn next(&mut self, cx: &mut Context<Self>) {
        if self.matches.is_empty() {
            return;
        }
        let next = match self.current {
            Some(i) => (i + 1) % self.matches.len(),
            None => 0,
        };
        self.current = Some(next);
        self.apply_to_editor(true, cx);
        cx.notify();
    }

    /// Jumps to the previous match, wrapping around to the last.
    pub fn prev(&mut self, cx: &mut Context<Self>) {
        if self.matches.is_empty() {
            return;
        }
        let prev = match self.current {
            Some(0) | None => self.matches.len() - 1,
            Some(i) => i - 1,
        };
        self.current = Some(prev);
        self.apply_to_editor(true, cx);
        cx.notify();
    }

    fn toggle_case(&mut self, cx: &mut Context<Self>) {
        self.case_sensitive = !self.case_sensitive;
        self.refresh(true, cx);
    }

    fn apply_to_editor(&self, jump: bool, cx: &mut Context<Self>) {
        let matches = self.matches.clone();
        let active = self.current;
        let active_range = active.and_then(|i| matches.get(i).cloned());
        self.editor.update(cx, |ed, cx| {
            ed.set_search_matches(matches, active, cx);
            if jump && let Some(range) = active_range {
                ed.select_range(range, cx);
            }
        });
    }

    fn count_label(&self, cx: &Context<Self>) -> Option<String> {
        if self.input.read(cx).value().is_empty() {
            return None;
        }
        if self.matches.is_empty() {
            return Some("0/0".to_owned());
        }
        let current = self.current.map_or(0, |i| i + 1);
        Some(format!("{current}/{}", self.matches.len()))
    }
}

impl Render for FindBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.count_label(cx);
        let has_matches = !self.matches.is_empty();
        let t = cx.theme();
        let (border, bg, fg, muted, radius) = (
            t.border,
            t.popover,
            t.popover_foreground,
            t.muted_foreground,
            t.radius,
        );

        let nav_button = |id: &'static str, icon: IconName, tip: &'static str| {
            Button::new(id)
                .ghost()
                .small()
                .w(px(24.0))
                .h(px(24.0))
                .px_0()
                .tooltip(tip)
                .child(Icon::new(icon).size_3p5())
        };

        h_flex()
            .p_1p5()
            .gap_1()
            .items_center()
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .shadow_md()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(FindBarEvent::Closed);
                } else if e.keystroke.key == "f3" {
                    cx.stop_propagation();
                    if e.keystroke.modifiers.shift {
                        this.prev(cx);
                    } else {
                        this.next(cx);
                    }
                } else if e.keystroke.key == "enter" && e.keystroke.modifiers.shift {
                    cx.stop_propagation();
                    this.prev(cx);
                }
            }))
            .child(div().w(px(200.0)).child(Input::new(&self.input).small()))
            .when_some(count, |d, text| {
                d.child(
                    div()
                        .px_1()
                        .text_xs()
                        .text_color(muted)
                        .whitespace_nowrap()
                        .child(text),
                )
            })
            .child(
                Button::new("find-case")
                    .ghost()
                    .small()
                    .w(px(24.0))
                    .h(px(24.0))
                    .px_0()
                    .selected(self.case_sensitive)
                    .tooltip("Match case")
                    .child(div().text_xs().font_medium().child("Aa"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_case(cx))),
            )
            .child(
                nav_button(
                    "find-prev",
                    IconName::ChevronUp,
                    "Previous match (Shift+Enter)",
                )
                .disabled(!has_matches)
                .on_click(cx.listener(|this, _, _, cx| this.prev(cx))),
            )
            .child(
                nav_button("find-next", IconName::ChevronDown, "Next match (Enter)")
                    .disabled(!has_matches)
                    .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
            )
            .child(
                nav_button("find-close", IconName::Close, "Close (Escape)")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(FindBarEvent::Closed))),
            )
    }
}
