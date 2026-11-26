//! Material 3 exposed dropdown menu (a "select"): a text-field-like box that opens a [`Menu`].
//!
//! ```ignore
//! let fruit = cx.new(|cx| {
//!     Dropdown::new(cx).label("Fruit").options(["Apple", "Banana", "Cherry"]).outlined()
//! });
//! cx.subscribe(&fruit, |_, _, ev: &DropdownEvent, _| { ... }).detach();
//! ```

use std::time::{Duration, Instant};

use gpui::{
    Context, ElementId, EventEmitter, IntoElement, Render, SharedString, Window, div, prelude::*,
    px,
};

use super::icon::{Icon, IconName};
use super::menu::{Menu, MenuItem};
use crate::animation::{duration, lerp, lerp_color, transition};
use crate::interaction::focusable;
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, TypographyExt, shape, type_scale};

#[derive(Clone, Copy, Debug)]
pub enum DropdownEvent {
    /// The index of the newly chosen option.
    Change(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DropdownVariant {
    #[default]
    Filled,
    Outlined,
}

pub struct Dropdown {
    label: SharedString,
    options: Vec<SharedString>,
    selected: Option<usize>,
    open: bool,
    variant: DropdownVariant,
    width: f32,
    disabled: bool,
    /// When the menu was last dismissed by an outside click. The same click then lands on the
    /// field and would immediately re-open the menu, so clicks right after a dismissal are ignored.
    dismissed_at: Option<Instant>,
    background: Option<crate::theme::Surface>,
}

impl EventEmitter<DropdownEvent> for Dropdown {}

impl Dropdown {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            label: "".into(),
            options: Vec::new(),
            selected: None,
            open: false,
            variant: DropdownVariant::Filled,
            width: 240.0,
            disabled: false,
            dismissed_at: None,
            background: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
    pub fn options<S: Into<SharedString>>(mut self, options: impl IntoIterator<Item = S>) -> Self {
        self.options = options.into_iter().map(Into::into).collect();
        self
    }
    pub fn selected(mut self, index: usize) -> Self {
        self.selected = Some(index);
        self
    }
    pub fn outlined(mut self) -> Self {
        self.variant = DropdownVariant::Outlined;
        self
    }
    pub fn width(mut self, px: f32) -> Self {
        self.width = px;
        self
    }
    /// The surface level behind the field, used for the outlined variant's label notch
    /// (default `Surface::Surface`). See `TextField::placed_on`.
    pub fn placed_on(mut self, surface: crate::theme::Surface) -> Self {
        self.background = Some(surface);
        self
    }
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }

    /// Index of the chosen option, if any.
    pub fn selected_index(&self) -> Option<usize> {
        self.selected
    }
    pub fn selected_value(&self) -> Option<SharedString> {
        self.selected.and_then(|i| self.options.get(i).cloned())
    }
}

impl Render for Dropdown {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let view = cx.entity();
        let key = cx.entity_id().as_u64();
        let outlined = self.variant == DropdownVariant::Outlined;
        let has_value = self.selected.is_some();

        // 0.0 = label rests inside the field, 1.0 = floated (when open or a value is shown)
        let p = transition(
            ElementId::Name(format!("dd-label-{key}").into()),
            if self.open || has_value { 1.0 } else { 0.0 },
            duration::SHORT,
            window,
            cx,
        );
        let focus_p = transition(
            ElementId::Name(format!("dd-focus-{key}").into()),
            if self.open { 1.0 } else { 0.0 },
            duration::SHORT,
            window,
            cx,
        );
        let accent = if self.disabled {
            c.on_surface.opacity(0.38)
        } else {
            lerp_color(c.on_surface_variant, c.primary, focus_p)
        };
        let border_w = lerp(1.0, 2.0, focus_p);

        let field_id = ElementId::Name(format!("dd-field-{key}").into());
        let ripple_color = c.on_surface.opacity(0.12);
        let radius = if outlined {
            shape::EXTRA_SMALL
        } else {
            shape::NONE
        };
        let base = div().id(field_id.clone());
        let base = if self.disabled {
            base
        } else {
            ripple(base, &field_id, ripple_color, radius, window, cx)
        };

        let label = div()
            .absolute()
            .text_color(accent)
            .text_size(px(lerp(16.0, 12.0, p)))
            .line_height(px(lerp(24.0, 16.0, p)))
            .map(|d| {
                if outlined {
                    d.top(px(lerp(16.0, -8.0, p)))
                        .left(px(lerp(16.0, 12.0, p)))
                        .px(px(lerp(0.0, 4.0, p)))
                        .bg(self
                            .background
                            .map_or(c.surface, |s| s.color(&c))
                            .opacity(p))
                } else {
                    d.top(px(lerp(16.0, 8.0, p))).left(px(16.0))
                }
            })
            .child(self.label.clone());

        let mut field = base
            .relative()
            .flex()
            .items_center()
            .h(px(56.0))
            .w(px(self.width))
            .px(px(16.0))
            .text_color(if self.disabled {
                c.on_surface.opacity(0.38)
            } else {
                c.on_surface
            })
            .type_style(type_scale::BODY_LARGE)
            .map(|d| {
                if outlined {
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
                            } else {
                                lerp_color(c.outline, c.primary, focus_p)
                            }),
                    )
                } else {
                    d.rounded_t(shape::EXTRA_SMALL)
                        .bg(if self.disabled {
                            c.on_surface.opacity(0.04)
                        } else {
                            c.surface_container_highest
                        })
                        .border_b(px(border_w))
                        .border_color(lerp_color(c.on_surface_variant, c.primary, focus_p))
                }
            })
            .child(label)
            .child(
                div()
                    .flex_1()
                    // keep the value below a floated label in the filled variant
                    .when(!outlined && has_value, |d| d.pt(px(14.0)))
                    .child(self.selected_value().unwrap_or_else(|| "".into())),
            )
            .child(
                Icon::new(IconName::ArrowDropDown)
                    .size(px(24.0))
                    .color(accent),
            );

        if !self.disabled {
            field = focusable(field.cursor_pointer(), vec![], cx).on_click(cx.listener(
                |this, _, _, cx| {
                    let just_dismissed = this
                        .dismissed_at
                        .is_some_and(|t| t.elapsed() < Duration::from_millis(250));
                    if !just_dismissed {
                        this.open = !this.open;
                        cx.notify();
                    }
                },
            ));
        }

        let dismiss_view = view.clone();
        let items = self.options.iter().enumerate().map(|(i, label)| {
            let item_view = view.clone();
            let mut item = MenuItem::new(
                ElementId::Name(format!("dd-item-{key}-{i}").into()),
                label.clone(),
            )
            .on_click(move |_, _, cx| {
                item_view.update(cx, |this, cx| {
                    this.selected = Some(i);
                    this.open = false;
                    cx.emit(DropdownEvent::Change(i));
                    cx.notify();
                });
            });
            if self.selected == Some(i) {
                item = item.icon(IconName::Check);
            }
            item
        });

        div()
            .relative()
            .w(px(self.width))
            .flex_none()
            .child(field)
            .child(
                Menu::new()
                    .open(self.open)
                    .width(self.width)
                    .offset(0.0)
                    .on_dismiss(move |_, cx| {
                        dismiss_view.update(cx, |this, cx| {
                            if this.open {
                                this.open = false;
                                this.dismissed_at = Some(Instant::now());
                                cx.notify();
                            }
                        });
                    })
                    .items(items),
            )
    }
}
