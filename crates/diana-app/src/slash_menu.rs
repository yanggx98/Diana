//! The slash menu: a small list of commands shown under the caret. It never takes the focus
//! (typing and the keyboard shortcuts stay with the editor); the workspace feeds it the query
//! and the Up / Down / Enter keys, and it only reports what was picked.

use diana_core::slash::{self, SlashAction, SlashCommand};
use gpui::{
    Context, EventEmitter, FocusHandle, IntoElement, MouseButton, Render, ScrollHandle, Window,
    div, prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme, Icon, h_flex, v_flex};

use crate::i18n::{Language, translation};

/// Width of the menu in pixels.
pub const WIDTH: f32 = 280.0;
/// Height of one row in pixels.
const ROW: f32 = 28.0;
/// Padding around the rows (top and bottom), in pixels.
const PAD: f32 = 6.0;
/// Rows shown before the list scrolls.
const MAX_ROWS: usize = 8;

/// What the menu reports to the workspace.
pub enum SlashMenuEvent {
    /// A command was chosen (Enter, Tab or a click).
    Picked(SlashAction),
}

pub struct SlashMenu {
    trigger: Option<slash::SlashTrigger>,
    items: Vec<&'static SlashCommand>,
    selected: usize,
    scroll: ScrollHandle,
    /// Gets the focus back after a click, so the editor keeps the caret.
    return_focus: FocusHandle,
}

impl EventEmitter<SlashMenuEvent> for SlashMenu {}

fn title(item: &SlashCommand) -> &'static str {
    translation(&format!("slash.{}", item.id)).unwrap_or(item.title)
}

fn matching_commands(trigger: &slash::SlashTrigger) -> Vec<&'static SlashCommand> {
    slash::filter_for_with(trigger, |item| Some(title(item)))
}

pub(crate) fn has_matches(trigger: &slash::SlashTrigger) -> bool {
    !matching_commands(trigger).is_empty()
}

fn icon_for(action: SlashAction) -> IconName {
    match action {
        SlashAction::Heading(1) => IconName::Heading1,
        SlashAction::Heading(2) => IconName::Heading2,
        SlashAction::Heading(_) => IconName::Heading3,
        SlashAction::Bullet => IconName::List,
        SlashAction::Numbered => IconName::ListOrdered,
        SlashAction::Task => IconName::ListChecks,
        SlashAction::Quote => IconName::Quote,
        SlashAction::Callout => IconName::Info,
        SlashAction::CodeBlock => IconName::Code,
        SlashAction::Mermaid => IconName::Workflow,
        SlashAction::PlantUml => IconName::Workflow,
        SlashAction::Math => IconName::Sigma,
        SlashAction::LinkCard => IconName::Bookmark,
        SlashAction::Table => IconName::Table,
        SlashAction::Divider => IconName::Minus,
        SlashAction::Image => IconName::Image,
        SlashAction::Drawing => IconName::PenTool,
        SlashAction::Attachment => IconName::Paperclip,
        SlashAction::Link => IconName::Link,
        SlashAction::Properties => IconName::Tag,
        SlashAction::Emoji => IconName::Sticker,
        SlashAction::Date => IconName::Calendar,
        SlashAction::Time => IconName::Clock,
        SlashAction::DateTime => IconName::CalendarClock,
        SlashAction::FormatSpacing => IconName::Sparkles,
    }
}

impl SlashMenu {
    pub fn new(return_focus: FocusHandle, cx: &mut Context<Self>) -> Self {
        cx.observe_global::<Language>(|this, cx| {
            if let Some(trigger) = this.trigger.clone() {
                this.set(&trigger, cx);
            }
        })
        .detach();
        Self {
            trigger: None,
            items: Vec::new(),
            selected: 0,
            scroll: ScrollHandle::new(),
            return_focus,
        }
    }

    /// Shows the commands matching `query`. The selection stays where it is while the list is
    /// the same and goes back to the first row when the list changes.
    pub fn set(&mut self, trigger: &slash::SlashTrigger, cx: &mut Context<Self>) {
        self.trigger = Some(trigger.clone());
        let items = matching_commands(trigger);
        let same = items.len() == self.items.len()
            && items.iter().zip(&self.items).all(|(a, b)| a.id == b.id);
        if !same {
            self.items = items;
            self.selected = 0;
            self.scroll.scroll_to_item(0);
        }
        cx.notify();
    }

    /// Moves the selection one row, wrapping around at the ends.
    pub fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        self.selected = if down {
            (self.selected + 1) % n
        } else {
            (self.selected + n - 1) % n
        };
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    /// Chooses the selected command.
    pub fn accept(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = self.items.get(self.selected) {
            cx.emit(SlashMenuEvent::Picked(item.action));
        }
    }

    /// The rows and the height they take, for placing the menu.
    pub fn height(&self) -> f32 {
        self.items.len().min(MAX_ROWS) as f32 * ROW + 2.0 * PAD + 2.0
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

impl Render for SlashMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, hover, active) = {
            let t = cx.theme();
            (t.muted_foreground, t.list_hover, t.sidebar_accent)
        };
        let rows = self.items.iter().enumerate().map(|(i, item)| {
            let action = item.action;
            h_flex()
                .id(("slash-item", i))
                .h(px(ROW))
                .flex_none()
                .px_2()
                .gap_2()
                .items_center()
                .rounded(px(crate::popover::ITEM_RADIUS))
                .cursor_pointer()
                .text_sm()
                .when(i == self.selected, |d| d.bg(active))
                .hover(move |d| d.bg(hover))
                .child(Icon::new(icon_for(action)).size_3p5())
                .child(div().flex_1().child(title(item)))
                .child(div().text_xs().text_color(muted).child(item.hint))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.selected != i {
                        this.selected = i;
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.focus(&this.return_focus, cx);
                        this.selected = i;
                        this.accept(cx);
                    }),
                )
        });
        // The padding sits on the outer box and the rows scroll in an inner one: padding of a
        // scrolling box scrolls away with the rows.
        crate::popover::surface(
            v_flex()
                .id("slash-menu")
                .w(px(WIDTH))
                .h(px(self.height()))
                .p(px(PAD))
                // the menu is over the note: its clicks and wheel are its own
                .occlude(),
            cx,
        )
        .child(
            v_flex()
                .id("slash-rows")
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .children(rows),
        )
    }
}
