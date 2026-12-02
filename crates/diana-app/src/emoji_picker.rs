//! The emoji picker: a search box over a grid of emojis (recent ones first, then the Unicode
//! groups). It only reports what was chosen; the code that opens it decides what to do.

use crate::i18n::{self, tr};
use std::{collections::HashSet, ops::Range, rc::Rc, sync::OnceLock};

use diana_core::emoji::{self, Emoji};
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, MouseButton,
    MouseDownEvent, Render, ScrollStrategy, SharedString, Subscription, TextRun,
    UniformListScrollHandle, Window, div, img, prelude::*, px, uniform_list,
};

use crate::emoji_packs;
use gpui_kit::component::{
    ActiveTheme, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};

/// Emojis per grid row (Notion-style 9-column grid).
const COLUMNS: usize = 9;
/// Side of one grid cell, and the height of every list row (headings included).
const CELL: f32 = 32.0;
/// Width and height of the whole picker.
pub const WIDTH: f32 = COLUMNS as f32 * CELL + 28.0;
pub const HEIGHT: f32 = 368.0;

/// What the picker reports.
pub enum PickerEvent {
    /// An emoji was chosen.
    Picked(String),
    /// tr("remove_icon") was pressed (only when the picker was opened with it).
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

fn has_glyph(window: &Window, text: &str) -> bool {
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let layout = window
        .text_system()
        .layout_line(text, px(20.0), &[run], None);
    !layout.runs.is_empty()
        && layout
            .runs
            .iter()
            .flat_map(|r| &r.glyphs)
            .all(|g| g.id.0 != 0)
}

/// Returns the set of base emojis the system font can actually render (cached once per process),
/// or `None` when the text system is a headless/mock stub.
fn supported_emojis(window: &Window, cx: &gpui::App) -> Option<&'static HashSet<&'static str>> {
    static SUPPORTED: OnceLock<Option<HashSet<&'static str>>> = OnceLock::new();
    let system = SUPPORTED
        .get_or_init(|| {
            if !has_glyph(window, "😀") {
                return None;
            }
            let mut set = HashSet::new();
            for (_, list) in emoji::groups() {
                for e in list {
                    if has_glyph(window, e.as_str()) {
                        set.insert(e.as_str());
                    }
                }
            }
            Some(set)
        })
        .as_ref();
    if emoji_packs::active_id(cx).is_some() {
        // When an emoji pack is active, let build_rows check pack_contains dynamically.
        return system;
    }
    system
}

/// The rows for `query`: with no query the recent emojis, then every group; with one, the matches.
fn build_rows(
    query: &str,
    recent: &[String],
    supported: Option<&HashSet<&'static str>>,
    pack_active: bool,
    pack_check: impl Fn(&str) -> bool,
) -> Vec<Row> {
    let keep = |e: &&'static Emoji| {
        if pack_active {
            pack_check(e.as_str())
        } else {
            supported.is_none_or(|set| set.contains(e.as_str()))
        }
    };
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
            recent
                .iter()
                .filter_map(|s| emoji::get(s))
                .filter(keep)
                .collect(),
        );
        for (group, list) in emoji::groups() {
            let filtered: Vec<_> = list.into_iter().filter(keep).collect();
            section(emoji::group_title(group), filtered);
        }
    } else {
        let filtered: Vec<_> = emoji::search(query).into_iter().filter(keep).collect();
        section("Results", filtered);
    }
    rows
}

/// A cell of the grid: its row in the list of rows and its column in that row.
type Pos = (usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Left,
    Right,
    Up,
    Down,
}

/// The first emoji of the grid.
fn first_pos(rows: &[Row]) -> Option<Pos> {
    rows.iter()
        .position(|r| matches!(r, Row::Cells(c) if !c.is_empty()))
        .map(|row| (row, 0))
}

/// Where one arrow key takes the highlight from `from`. Without a highlight any arrow gives the
/// first emoji. Left and right wrap to the neighbouring row, up and down keep the column (as far
/// as the shorter row allows); at the ends the highlight stays.
fn step(rows: &[Row], from: Option<Pos>, dir: Step) -> Option<Pos> {
    let Some((row, col)) = from else {
        return first_pos(rows);
    };
    let len = |i: usize| match rows.get(i) {
        Some(Row::Cells(c)) if !c.is_empty() => Some(c.len()),
        _ => None,
    };
    let previous = || (0..row).rev().find_map(|i| len(i).map(|n| (i, n)));
    let next = || (row + 1..rows.len()).find_map(|i| len(i).map(|n| (i, n)));
    let moved = match dir {
        Step::Left if col > 0 => Some((row, col - 1)),
        Step::Left => previous().map(|(i, n)| (i, n - 1)),
        Step::Right if len(row).is_some_and(|n| col + 1 < n) => Some((row, col + 1)),
        Step::Right => next().map(|(i, _)| (i, 0)),
        Step::Up => previous().map(|(i, n)| (i, col.min(n - 1))),
        Step::Down => next().map(|(i, n)| (i, col.min(n - 1))),
    };
    moved.or(from)
}

#[derive(Clone, Debug, PartialEq)]
struct SectionTab {
    title: SharedString,
    icon: &'static str,
    row_index: usize,
}

fn section_icon(title: &str) -> &'static str {
    match title {
        "Recent" => "🕒",
        "Smileys & Emotion" => "😀",
        "People & Body" => "👋",
        "Animals & Nature" => "🌿",
        "Food & Drink" => "🍔",
        "Travel & Places" => "✈️",
        "Activities" => "⚽",
        "Objects" => "💡",
        "Symbols" => "❤️",
        "Flags" => "🏳️",
        _ => "•",
    }
}

fn section_label(title: &str) -> &str {
    let key = match title {
        "Recent" => "emoji_recent",
        "Results" => "emoji_results",
        "Smileys & Emotion" => "emoji_smileys",
        "People & Body" => "emoji_people",
        "Animals & Nature" => "emoji_animals",
        "Food & Drink" => "emoji_food",
        "Travel & Places" => "emoji_travel",
        "Activities" => "emoji_activities",
        "Objects" => "emoji_objects",
        "Symbols" => "emoji_symbols",
        "Flags" => "emoji_flags",
        _ => return title,
    };
    tr(key)
}

fn build_tabs(rows: &[Row]) -> Vec<SectionTab> {
    rows.iter()
        .enumerate()
        .filter_map(|(i, r)| match r {
            Row::Heading(title) if title.as_ref() != "Results" => Some(SectionTab {
                title: title.clone(),
                icon: section_icon(title.as_ref()),
                row_index: i,
            }),
            _ => None,
        })
        .collect()
}

pub struct EmojiPicker {
    search: Entity<InputState>,
    recent: Vec<String>,
    supported: Option<&'static HashSet<&'static str>>,
    rows: Rc<Vec<Row>>,
    tabs: Vec<SectionTab>,
    active_tab: usize,
    scroll: UniformListScrollHandle,
    /// The highlighted emoji; Enter picks it.
    cursor: Option<Pos>,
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
    /// tr("remove_icon") button.
    pub fn new(
        recent: Vec<String>,
        allow_remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let supported = supported_emojis(window, cx);
        let search = i18n::input("search_emoji", window, cx);
        search.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe(&search, |this, state, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                let query = state.read(cx).value().to_string();
                let pack_active = emoji_packs::active_id(cx).is_some();
                let rows = build_rows(&query, &this.recent, this.supported, pack_active, |s| {
                    emoji_packs::pack_contains(s, cx)
                });
                this.tabs = if query.trim().is_empty() {
                    build_tabs(&rows)
                } else {
                    Vec::new()
                };
                this.active_tab = 0;
                this.cursor = first_pos(&rows);
                this.rows = Rc::new(rows);
                this.variants_of = None;
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                // Enter takes the highlighted emoji (the first match until an arrow moved it)
                if let Some(e) = this.cursor.and_then(|pos| this.emoji_at(pos)) {
                    this.pick(e, cx);
                }
            }
            _ => {}
        });
        let pack_active = emoji_packs::active_id(cx).is_some();
        let rows = build_rows("", &recent, supported, pack_active, |s| {
            emoji_packs::pack_contains(s, cx)
        });
        let tabs = build_tabs(&rows);
        Self {
            cursor: first_pos(&rows),
            rows: Rc::new(rows),
            tabs,
            active_tab: 0,
            scroll: UniformListScrollHandle::new(),
            search,
            recent,
            supported,
            variants_of: None,
            allow_remove,
            focus: cx.focus_handle(),
            _sub: sub,
        }
    }

    fn pick(&mut self, emoji: &'static Emoji, cx: &mut Context<Self>) {
        cx.emit(PickerEvent::Picked(emoji.as_str().to_owned()));
    }

    fn emoji_at(&self, (row, col): Pos) -> Option<&'static Emoji> {
        match self.rows.get(row)? {
            Row::Cells(cells) => cells.get(col).copied(),
            Row::Heading(_) => None,
        }
    }

    /// Moves the highlight and scrolls it into view.
    fn step_cursor(&mut self, dir: Step, cx: &mut Context<Self>) {
        self.cursor = step(&self.rows, self.cursor, dir);
        if let Some((row, _)) = self.cursor {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        self.variants_of = None;
        cx.notify();
    }

    fn cell(
        &self,
        cell_id: (&'static str, usize),
        emoji: &'static Emoji,
        highlighted: bool,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let has_variants = emoji.skin_tones().is_some();
        let (hover_bg, active_bg) = {
            let t = cx.theme();
            (t.list_hover, t.sidebar_accent)
        };
        let content = match emoji_packs::image_for_size(emoji.as_str(), 22.0, scale, cx) {
            Some(image) => img(image)
                .size(px(22.0))
                .object_fit(gpui::ObjectFit::Contain)
                .into_any_element(),
            None => div()
                .text_xl()
                .child(emoji.as_str().to_owned())
                .into_any_element(),
        };
        div()
            .id(cell_id)
            .flex()
            .items_center()
            .justify_center()
            .w(px(CELL))
            .h(px(CELL))
            .rounded(px(crate::popover::ITEM_RADIUS))
            .cursor_pointer()
            .when(highlighted, |d| d.bg(active_bg))
            .hover(move |d| d.bg(hover_bg))
            .child(content)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.pick(emoji, cx);
                }),
            )
            // right-click: the skin tones of this emoji
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.variants_of = has_variants.then_some(emoji);
                    cx.notify();
                }),
            )
    }

    fn render_row(
        &self,
        index: usize,
        row: &Row,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match row {
            Row::Heading(title) => div()
                .h(px(CELL))
                .flex()
                .items_end()
                .pb_1()
                .px_1()
                .text_xs()
                .font_medium()
                .text_color(cx.theme().muted_foreground)
                .child(SharedString::from(section_label(title.as_ref()).to_owned()))
                .into_any_element(),
            Row::Cells(cells) => h_flex()
                .h(px(CELL))
                .children(cells.iter().enumerate().map(|(col, e)| {
                    self.cell(
                        ("emoji-cell", index * COLUMNS + col),
                        e,
                        self.cursor == Some((index, col)),
                        scale,
                        cx,
                    )
                }))
                .into_any_element(),
        }
    }
}

impl Render for EmojiPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = window.scale_factor();
        let rows = self.rows.clone();
        let count = rows.len();
        let variants: Vec<&'static Emoji> =
            self.variants_of.map(emoji::variants).unwrap_or_default();
        let (muted, border, hover_bg, active_accent, soft_bg) = {
            let t = cx.theme();
            (
                t.muted_foreground,
                t.border,
                t.list_hover,
                t.primary,
                t.muted.opacity(0.55),
            )
        };
        crate::popover::surface(
            v_flex()
                .w(px(WIDTH))
                .h(px(HEIGHT))
                .p_2()
                .gap_1p5()
                .occlude(),
            cx,
        )
        .track_focus(&self.focus)
        .on_key_down(cx.listener(|_, e: &gpui::KeyDownEvent, _, cx| {
            if e.keystroke.key == "escape" {
                cx.emit(PickerEvent::Closed);
            }
        }))
        // arrows move the highlight; the search box would take them first, so this listens in
        // the capture phase. Left and right keep editing the query while there is one.
        .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
            let m = &e.keystroke.modifiers;
            if m.control || m.alt || m.shift || m.platform {
                return;
            }
            let typing = !this.search.read(cx).value().is_empty();
            let dir = match e.keystroke.key.as_str() {
                "up" => Step::Up,
                "down" => Step::Down,
                "left" if !typing => Step::Left,
                "right" if !typing => Step::Right,
                _ => return,
            };
            this.step_cursor(dir, cx);
            cx.stop_propagation();
        }))
        // Notion-style top search bar with optional Remove action on the right
        .child(
            h_flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(Input::new(&self.search).small()),
                )
                .when(self.allow_remove, |d| {
                    d.child(
                        Button::new("emoji-remove")
                            .ghost()
                            .xsmall()
                            .label(tr("remove_icon"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(PickerEvent::Removed))),
                    )
                }),
        )
        .when(!variants.is_empty(), |d| {
            d.child(
                h_flex()
                    .h(px(CELL + 4.0))
                    .flex_none()
                    .px_1p5()
                    .rounded(px(crate::popover::ITEM_RADIUS))
                    .bg(soft_bg)
                    .items_center()
                    .gap_0p5()
                    .child(
                        div()
                            .text_xs()
                            .pr_1()
                            .text_color(muted)
                            .child(tr("skin_tone")),
                    )
                    .children(
                        variants
                            .iter()
                            .enumerate()
                            .map(|(i, e)| self.cell(("emoji-variant", i), e, false, scale, cx)),
                    ),
            )
        })
        .child(
            uniform_list(
                "emoji-grid",
                count,
                cx.processor(move |this, range: Range<usize>, window, cx| {
                    let scale = window.scale_factor();
                    range
                        .filter_map(|i| rows.get(i).map(|row| (i, row)))
                        .map(|(i, row)| this.render_row(i, row, scale, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h(px(0.0)),
        )
        // Notion-style bottom category strip with thin active indicator bar
        .when(!self.tabs.is_empty(), |d| {
            let tabs = self.tabs.iter().enumerate().map(|(idx, tab)| {
                let row_index = tab.row_index;
                let selected = self.active_tab == idx;
                let icon = match emoji_packs::image_for_size(tab.icon, 16.0, scale, cx) {
                    Some(image) => img(image)
                        .size(px(16.0))
                        .object_fit(gpui::ObjectFit::Contain)
                        .into_any_element(),
                    None => div().text_sm().child(tab.icon).into_any_element(),
                };
                v_flex()
                    .id(("emoji-cat", idx))
                    .w(px(28.0))
                    .h(px(28.0))
                    .items_center()
                    .justify_center()
                    .relative()
                    .rounded(px(crate::popover::ITEM_RADIUS))
                    .cursor_pointer()
                    .when(!selected, |d| d.opacity(0.65))
                    .hover(move |d| d.bg(hover_bg).opacity(1.0))
                    .child(icon)
                    .when(selected, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .w(px(14.0))
                                .h(px(2.0))
                                .rounded_full()
                                .bg(active_accent),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.active_tab = idx;
                            this.scroll.scroll_to_item(row_index, ScrollStrategy::Top);
                            cx.notify();
                        }),
                    )
            });
            d.child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .pt_1()
                    .border_t_1()
                    .border_color(border)
                    .children(tabs),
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
        let rows = build_rows(
            "",
            &["🚀".into(), "not an emoji".into()],
            None,
            false,
            |_| false,
        );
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
        assert_eq!(
            headings(&build_rows("  ", &[], None, false, |_| false))[0],
            "Smileys & Emotion"
        );
    }

    #[test]
    fn a_query_shows_only_the_matches() {
        let rows = build_rows("rocket", &["😀".into()], None, false, |_| false);
        assert_eq!(headings(&rows), ["Results"]);
        let Row::Cells(first) = &rows[1] else {
            panic!("cells after the heading")
        };
        assert_eq!(first[0].as_str(), "🚀");
        assert!(build_rows("zzzzqq", &[], None, false, |_| false).is_empty());
    }

    #[test]
    fn supported_filter_hides_missing_glyphs() {
        let only_rocket = HashSet::from(["🚀"]);
        let rows = build_rows("rocket", &[], Some(&only_rocket), false, |_| false);
        assert_eq!(headings(&rows), ["Results"]);
        let Row::Cells(cells) = &rows[1] else {
            panic!("cells after the heading")
        };
        assert_eq!(cells.len(), 1);
        assert_eq!(cells[0].as_str(), "🚀");
        assert!(build_rows("smile", &[], Some(&only_rocket), false, |_| false).is_empty());
    }

    #[test]
    fn active_pack_shows_only_pack_emojis_without_system_fallbacks() {
        let system = HashSet::from(["🚀", "😀"]);
        let rows = build_rows("", &[], Some(&system), true, |s| s == "🚀");
        let shown: Vec<&str> = rows
            .iter()
            .flat_map(|r| match r {
                Row::Cells(c) => c.iter().map(|e| e.as_str()).collect::<Vec<_>>(),
                Row::Heading(_) => Vec::new(),
            })
            .collect();
        assert_eq!(shown, ["🚀"]);
    }

    #[test]
    fn arrows_move_the_highlight_across_rows_and_stop_at_the_ends() {
        let rows = build_rows("", &["🚀".into()], None, false, |_| false);
        // row 0: "Recent" heading, row 1: one recent emoji, row 2: heading, row 3: a full row
        let first = first_pos(&rows).unwrap();
        assert_eq!(first, (1, 0));
        assert_eq!(step(&rows, None, Step::Left), Some(first));
        assert_eq!(step(&rows, Some(first), Step::Left), Some(first));
        assert_eq!(step(&rows, Some(first), Step::Up), Some(first));
        assert_eq!(step(&rows, Some(first), Step::Right), Some((3, 0)));
        assert_eq!(step(&rows, Some(first), Step::Down), Some((3, 0)));
        // down keeps the column up to the end of the shorter row; up from row 3 skips the heading
        assert_eq!(step(&rows, Some((3, 5)), Step::Up), Some((1, 0)));
        assert_eq!(step(&rows, Some((3, 0)), Step::Left), Some((1, 0)));
        assert_eq!(
            step(&rows, Some((3, COLUMNS - 1)), Step::Right),
            Some((4, 0))
        );
        assert_eq!(step(&rows, Some((3, 3)), Step::Left), Some((3, 2)));
        assert_eq!(step(&rows, Some((3, 3)), Step::Right), Some((3, 4)));
        assert_eq!(first_pos(&[]), None);
    }

    #[test]
    fn section_tabs_point_to_their_heading_rows() {
        let rows = build_rows("", &["🚀".into()], None, false, |_| false);
        let tabs = build_tabs(&rows);
        assert_eq!(tabs[0].title.as_ref(), "Recent");
        assert_eq!(tabs[0].row_index, 0);
        assert_eq!(tabs[1].title.as_ref(), "Smileys & Emotion");
        assert_eq!(tabs[1].row_index, 2);
        assert_eq!(tabs.len(), 10);
    }
}
