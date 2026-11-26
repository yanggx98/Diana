//! The text field's chrome: container, label, icons, outline / underline and supporting row.
//! The text itself is painted by [`super::element::TextElement`].

use gpui::{
    AnyElement, Context, CursorStyle, ElementId, IntoElement, MouseButton, Render, Window, div,
    prelude::*, px,
};

use super::element::TextElement;
use super::*;
use crate::animation::{duration, lerp, lerp_color, transition};
use crate::components::icon::Icon;
use crate::components::icon_button::IconButton;
use crate::theme::{ActiveTheme, TypographyExt, shape, type_scale};

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let key = cx.entity_id().as_u64();
        let focused = self.focus_handle.is_focused(window) && !self.disabled;
        let floated = focused || !self.content.is_empty();
        self.show_placeholder = self.label.is_none() || floated;

        let outlined = self.variant == TextFieldVariant::Outlined;
        let search = self.variant == TextFieldVariant::Search;
        let accent = if self.disabled {
            c.on_surface.opacity(0.38)
        } else if self.error {
            c.error
        } else if focused {
            c.primary
        } else {
            c.on_surface_variant
        };
        let text_color = if self.disabled {
            c.on_surface.opacity(0.38)
        } else {
            c.on_surface
        };
        let supporting_color = if self.error {
            c.error
        } else {
            c.on_surface_variant
        };

        // Focus transition: the indicator line / outline thickens 1 -> 2px and takes the accent.
        let focus_p = transition(
            ElementId::Name(format!("tf-focus-{key}").into()),
            if focused { 1.0 } else { 0.0 },
            duration::SHORT,
            window,
            cx,
        );
        let border_w = lerp(1.0, 2.0, focus_p);

        // 0.0 = label resting inside the field, 1.0 = floated above it; position, size and
        // the outlined notch background are all interpolated from this value.
        let p = transition(
            ElementId::Name(format!("tf-label-{key}").into()),
            if floated { 1.0 } else { 0.0 },
            duration::SHORT,
            window,
            cx,
        );

        let leading_icon = if search {
            Some(IconName::Search)
        } else {
            self.leading
        };
        let has_label = self.label.is_some() && !search;
        // text starts after the leading icon: 12 padding + 24 icon + 16 gap
        let text_left = if leading_icon.is_some() { 52.0 } else { 16.0 };

        let label = self.label.clone().filter(|_| !search).map(|l| {
            let base = div()
                .absolute()
                .text_color(accent)
                .text_size(px(lerp(16.0, 12.0, p)))
                .line_height(px(lerp(24.0, 16.0, p)));
            if outlined {
                base.top(px(lerp(16.0, -8.0, p)))
                    .left(px(lerp(text_left, 12.0, p)))
                    .px(px(lerp(0.0, 4.0, p)))
                    .bg(self
                        .background
                        .map_or(c.surface, |s| s.color(&c))
                        .opacity(p))
            } else {
                base.top(px(lerp(16.0, 8.0, p))).left(px(text_left))
            }
            .child(l)
        });

        // trailing widgets: search clear, password reveal, custom icon
        let mut trailing: Vec<AnyElement> = Vec::new();
        if search && !self.content.is_empty() {
            trailing.push(
                IconButton::new(
                    ElementId::Name(format!("tf-clear-{key}").into()),
                    IconName::Close,
                )
                .tooltip("Clear")
                .disabled(self.disabled)
                .on_click(cx.listener(|this, _, _, cx| this.set_text("", cx)))
                .into_any_element(),
            );
        }
        if self.password {
            let (icon, tip) = if self.reveal {
                (IconName::VisibilityOff, "Hide password")
            } else {
                (IconName::Visibility, "Show password")
            };
            trailing.push(
                IconButton::new(ElementId::Name(format!("tf-reveal-{key}").into()), icon)
                    .tooltip(tip)
                    .disabled(self.disabled)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reveal = !this.reveal;
                        this.after_move(cx);
                    }))
                    .into_any_element(),
            );
        }
        if let Some(icon) = self.trailing {
            trailing.push(
                IconButton::new(ElementId::Name(format!("tf-trailing-{key}").into()), icon)
                    .disabled(self.disabled)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(TextFieldEvent::TrailingClick)))
                    .into_any_element(),
            );
        }
        let has_trailing = !trailing.is_empty();

        // vertical room around the text: a filled field with a label keeps the floated label
        // above the text; everything else is centered in 56px (single line)
        let (pad_top, pad_bottom) = if has_label && !outlined {
            (24.0, 8.0)
        } else {
            (16.0, 16.0)
        };

        let mut field = div()
            .relative()
            .flex()
            .items_start()
            .gap(px(16.0))
            .w_full()
            .when(!self.multiline, |d| d.h(px(56.0)))
            .when(self.multiline, |d| d.min_h(px(56.0)))
            .pl(px(if leading_icon.is_some() { 12.0 } else { 16.0 }))
            .pr(px(if has_trailing { 8.0 } else { 16.0 }))
            .text_color(text_color)
            .type_style(type_scale::BODY_LARGE)
            .map(|d| {
                if outlined {
                    // The outline is a separate overlay painted *before* the label, so the
                    // floating label's background can cut a notch into it.
                    d.rounded(shape::EXTRA_SMALL).child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .rounded(shape::EXTRA_SMALL)
                            .border(px(border_w))
                            .border_color(if self.disabled {
                                c.on_surface.opacity(0.12)
                            } else if self.error {
                                c.error
                            } else {
                                lerp_color(c.outline, c.primary, focus_p)
                            }),
                    )
                } else if search {
                    d.rounded(shape::FULL).bg(if self.disabled {
                        c.on_surface.opacity(0.04)
                    } else {
                        c.surface_container_high
                    })
                } else {
                    // filled: the underline is an overlay too, so changing its thickness never
                    // moves the text (the field may be multi-line and auto-sized)
                    d.rounded_t(shape::EXTRA_SMALL)
                        .bg(if self.disabled {
                            c.on_surface.opacity(0.04)
                        } else {
                            c.surface_container_highest
                        })
                        .child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .w_full()
                                .h(px(border_w))
                                .bg(if self.error {
                                    c.error
                                } else {
                                    lerp_color(c.on_surface_variant, c.primary, focus_p)
                                }),
                        )
                }
            })
            .children(label)
            .when_some(leading_icon, |d, icon| {
                d.child(
                    div()
                        .flex_none()
                        .mt(px(16.0))
                        .child(Icon::new(icon).size(px(24.0)).color(c.on_surface_variant)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .pt(px(pad_top))
                    .pb(px(pad_bottom))
                    .child(TextElement { input: cx.entity() }),
            )
            .when(has_trailing, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .mt(px(8.0))
                        .children(trailing),
                )
            });

        if self.disabled {
            field = field.cursor(CursorStyle::OperationNotAllowed);
        } else {
            field = field
                .key_context(CONTEXT)
                .track_focus(&self.focus_handle)
                .cursor(CursorStyle::IBeam)
                .on_action(cx.listener(Self::backspace))
                .on_action(cx.listener(Self::delete))
                .on_action(cx.listener(Self::left))
                .on_action(cx.listener(Self::right))
                .on_action(cx.listener(Self::up))
                .on_action(cx.listener(Self::down))
                .on_action(cx.listener(Self::select_left))
                .on_action(cx.listener(Self::select_right))
                .on_action(cx.listener(Self::select_up))
                .on_action(cx.listener(Self::select_down))
                .on_action(cx.listener(Self::select_all))
                .on_action(cx.listener(Self::home))
                .on_action(cx.listener(Self::end))
                .on_action(cx.listener(Self::select_home))
                .on_action(cx.listener(Self::select_end))
                .on_action(cx.listener(Self::doc_start))
                .on_action(cx.listener(Self::doc_end))
                .on_action(cx.listener(Self::enter))
                .on_action(cx.listener(Self::submit))
                .on_action(cx.listener(Self::paste))
                .on_action(cx.listener(Self::cut))
                .on_action(cx.listener(Self::copy))
                .on_action(cx.listener(Self::undo))
                .on_action(cx.listener(Self::redo))
                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
                .on_mouse_move(cx.listener(Self::on_mouse_move))
                .on_scroll_wheel(cx.listener(Self::on_scroll));
        }

        // supporting text on the left, `n/max` counter on the right
        let counter = self
            .max_length
            .map(|max| format!("{}/{}", super::model::char_count(&self.content), max));
        let has_footer = self.supporting.is_some() || counter.is_some();

        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .w_full()
            .child(field)
            .when(has_footer, |d| {
                d.child(
                    div()
                        .flex()
                        .justify_between()
                        .gap(px(16.0))
                        .px(px(16.0))
                        .text_color(supporting_color)
                        .type_style(type_scale::BODY_SMALL)
                        .child(div().flex_1().children(self.supporting.clone()))
                        .children(counter),
                )
            })
    }
}
