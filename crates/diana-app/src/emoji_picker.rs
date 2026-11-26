//! The emoji picker: a search box over a grid of emojis (recent ones first, then the Unicode
//! groups). It only reports what was chosen; the code that opens it decides what to do.

use std::{ops::Range, rc::Rc};

use diana_core::emoji::{self, Emoji};
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, MouseButton,
    MouseDownEvent, Render, SharedString, Subscription, Window, div, prelude::*, px, uniform_list,
};
use gpui_kit::component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};

/// Emojis per grid row.
const COLUMNS: usize = 8;
/// Side of one grid cell, and the height of every list row (headings included).
const CELL: f32 = 32.0;
/// Width and height of the whole picker.
pub const WIDTH: f32 = COLUMNS as f32 * CELL + 28.0;
pub const HEIGHT: f32 = 360.0;

/// What the picker reports.
pub enum PickerEvent {
    /// An emoji was chosen.
    Picked(String),
    /// "Remove icon" was pressed (only when the picker was opened with it).
    Removed,
    /// The picker asked to be closed (Escape).
    Closed,
}

/// One row of the grid.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Heading(SharedString),
    Cells(Vec<&'static Emoji>),
}

/// The rows for `query`: with no query the recent emojis, then every group; with one, the matches.
fn build_rows(query: &str, recent: &[String]) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut section = |title: &str, list: Vec<&'static Emoji>| {
        if list.is_empty() {
            return;
        }
        rows.push(Row::Heading(title.to_owned().into()));
        rows.extend(list.chunks(COLUMNS).map(|c| Row::Cells(c.to_vec())));
    };
    if query.trim().is_empty() {
        section(
            "Recent",
            recent.iter().filter_map(|s| emoji::get(s)).collect(),
        );
        for (group, list) in emoji::groups() {
            section(emoji::group_title(group), list);
        }
    } else {
        section("Results", emoji::search(query));
    }
    rows
}

pub struct EmojiPicker {
    search: Entity<InputState>,
    recent: Vec<String>,
    rows: Rc<Vec<Row>>,
    /// The emoji whose skin tone variants are being shown.
    variants_of: Option<&'static Emoji>,
    allow_remove: bool,
    focus: FocusHandle,
    _sub: Subscription,
}

impl EventEmitter<PickerEvent> for EmojiPicker {}

impl Focusable for EmojiPicker {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EmojiPicker {
    /// `recent` is the list of recently picked emojis, newest first. `allow_remove` adds a
    /// "Remove icon" button.
    pub fn new(
        recent: Vec<String>,
        allow_remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search emoji"));
        search.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe(&search, |this, state, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                let query = state.read(cx).value().to_string();
                this.rows = Rc::new(build_rows(&query, &this.recent));
                this.variants_of = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                // Enter takes the first match
                let first = this.rows.iter().find_map(|r| match r {
                    Row::Cells(c) => c.first().copied(),
                    Row::Heading(_) => None,
                });
                if let Some(e) = first {
                    this.pick(e, cx);
                }
            }
            _ => {}
        });
        Self {
            rows: Rc::new(build_rows("", &recent)),
            search,
            recent,
            variants_of: None,
            allow_remove,
            focus: cx.focus_handle(),
            _sub: sub,
        }
    }

    fn pick(&mut self, emoji: &'static Emoji, cx: &mut Context<Self>) {
        cx.emit(PickerEvent::Picked(emoji.as_str().to_owned()));
    }

    fn cell(&self, emoji: &'static Emoji, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = SharedString::from(format!("emoji-{}", emoji.as_str()));
        let has_variants = emoji.skin_tones().is_some();
        Button::new(id)
            .ghost()
            .w(px(CELL))
            .h(px(CELL))
            .px_0()
            .tooltip(emoji.name().to_owned())
            .child(div().text_xl().child(emoji.as_str().to_owned()))
            .on_click(cx.listener(move |this, _, _, cx| this.pick(emoji, cx)))
            // right-click: the skin tones of this emoji
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.variants_of = has_variants.then_some(emoji);
                    cx.notify();
                }),
            )
    }

    fn render_row(&self, row: &Row, cx: &mut Context<Self>) -> gpui::AnyElement {
        match row {
            Row::Heading(title) => div()
                .h(px(CELL))
                .flex()
                .items_end()
                .pb_1()
                .px_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(title.clone())
                .into_any_element(),
            Row::Cells(cells) => h_flex()
                .h(px(CELL))
                .children(cells.iter().map(|e| self.cell(e, cx)))
                .into_any_element(),
        }
    }
}

impl Render for EmojiPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows.clone();
        let count = rows.len();
        let variants: Vec<&'static Emoji> =
            self.variants_of.map(emoji::variants).unwrap_or_default();
        let (border, bg, fg, muted) = {
            let t = cx.theme();
            (
                t.border,
                t.popover,
                t.popover_foreground,
                t.muted_foreground,
            )
        };
        let radius = cx.theme().radius;
        v_flex()
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .p_2()
            .gap_2()
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, e: &gpui::KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.emit(PickerEvent::Closed);
                }
            }))
            .child(Input::new(&self.search).small())
            .when(!variants.is_empty(), |d| {
                d.child(
                    h_flex()
                        .h(px(CELL))
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .child(div().text_xs().text_color(muted).child("Skin tone"))
                        .children(variants.iter().map(|e| self.cell(e, cx))),
                )
            })
            .child(
                uniform_list(
                    "emoji-grid",
                    count,
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|i| rows.get(i))
                            .map(|row| this.render_row(row, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .min_h(px(0.0)),
            )
            .when(self.allow_remove, |d| {
                d.child(
                    Button::new("emoji-remove")
                        .ghost()
                        .small()
                        .label("Remove icon")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(PickerEvent::Removed))),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headings(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .filter_map(|r| match r {
                Row::Heading(t) => Some(t.to_string()),
                Row::Cells(_) => None,
            })
            .collect()
    }

    #[test]
    fn without_a_query_recent_come_first_then_every_group() {
        let rows = build_rows("", &["🚀".into(), "not an emoji".into()]);
        let heads = headings(&rows);
        assert_eq!(heads[0], "Recent");
        assert_eq!(heads.len(), 10);
        let Row::Cells(first) = &rows[1] else {
            panic!("cells after the heading")
        };
        assert_eq!(first.len(), 1, "unknown strings are skipped");
        assert_eq!(first[0].as_str(), "🚀");
        assert!(rows.iter().all(|r| match r {
            Row::Cells(c) => c.len() <= COLUMNS,
            Row::Heading(_) => true,
        }));
    }

    #[test]
    fn no_recent_means_no_recent_section() {
        assert_eq!(headings(&build_rows("  ", &[]))[0], "Smileys & Emotion");
    }

    #[test]
    fn a_query_shows_only_the_matches() {
        let rows = build_rows("rocket", &["😀".into()]);
        assert_eq!(headings(&rows), ["Results"]);
        let Row::Cells(first) = &rows[1] else {
            panic!("cells after the heading")
        };
        assert_eq!(first[0].as_str(), "🚀");
        assert!(build_rows("zzzzqq", &[]).is_empty());
    }
}
