use gpui::{
    App, ClickEvent, CursorStyle, ElementId, Hsla, IntoElement, RenderOnce, SharedString, Window,
    div, prelude::*, px, transparent_black,
};

use super::button_shape::{ButtonShape, ButtonSize, corner_target, resting_shape};
use super::icon::{Icon, IconName};
use super::tooltip::Tooltip;
use crate::animation::{duration, transition};
use crate::interaction::focusable;
use crate::ripple::{is_pressed, ripple};
use crate::theme::{ActiveTheme, shape, state};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum IconButtonVariant {
    #[default]
    Standard,
    Filled,
    Tonal,
    Outlined,
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Material 3 icon button (supports toggle via `selected`).
///
/// By default it is the baseline 40dp round button. [`IconButton::size`] picks one of the five
/// sizes, and [`IconButton::shape`] picks `Round` or `Square` and turns on the M3 Expressive
/// morph: the corner shrinks while pressed, and a selected toggle swaps its resting shape.
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: IconName,
    variant: IconButtonVariant,
    size: ButtonSize,
    shape: Option<ButtonShape>,
    selected: bool,
    disabled: bool,
    on_click: Option<ClickHandler>,
    tooltip: Option<SharedString>,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, icon: IconName) -> Self {
        Self {
            id: id.into(),
            icon,
            variant: IconButtonVariant::Standard,
            size: ButtonSize::Small,
            shape: None,
            selected: false,
            disabled: false,
            on_click: None,
            tooltip: None,
        }
    }
    pub fn variant(mut self, v: IconButtonVariant) -> Self {
        self.variant = v;
        self
    }
    /// One of the five sizes (default `Small`, 40dp square).
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }
    /// `Round` or `Square`, and turns on the pressed-shape morph. Without it the button is a
    /// plain circle that does not change shape.
    pub fn shape(mut self, shape: ButtonShape) -> Self {
        self.shape = Some(shape);
        self
    }
    pub fn tooltip(mut self, t: impl Into<SharedString>) -> Self {
        self.tooltip = Some(t.into());
        self
    }
    pub fn selected(mut self, s: bool) -> Self {
        self.selected = s;
        self
    }
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use IconButtonVariant::*;
        let c = cx.theme().colors.clone();
        let sel = self.selected;
        let clear = transparent_black();
        let (bg, fg): (Hsla, Hsla) = match self.variant {
            Standard => (clear, if sel { c.primary } else { c.on_surface_variant }),
            Filled => {
                if sel {
                    (c.primary, c.on_primary)
                } else {
                    (c.surface_container_highest, c.primary)
                }
            }
            Tonal => {
                if sel {
                    (c.secondary_container, c.on_secondary_container)
                } else {
                    (c.surface_container_highest, c.on_surface_variant)
                }
            }
            Outlined => {
                if sel {
                    (c.inverse_surface, c.inverse_on_surface)
                } else {
                    (clear, c.on_surface_variant)
                }
            }
        };
        let (bg, fg) = if self.disabled {
            let bg = if matches!(self.variant, Standard | Outlined) {
                clear
            } else {
                c.on_surface.opacity(state::DISABLED_CONTAINER)
            };
            (bg, c.on_surface.opacity(state::DISABLED_CONTENT))
        } else {
            (bg, fg)
        };

        let id = self.id.clone();
        // A plain circle unless a shape was asked for; then the corner follows the shape and
        // shrinks while pressed.
        let corner = match self.shape {
            None => shape::FULL,
            Some(requested) => {
                let pressed = !self.disabled && is_pressed(&id, window, cx);
                let resting = resting_shape(requested, Some(sel));
                px(transition(
                    (id.clone(), "corner"),
                    corner_target(self.size, resting, pressed),
                    duration::SHORT,
                    window,
                    cx,
                ))
            }
        };
        let base = div().id(self.id);
        let base = if self.disabled {
            base
        } else {
            ripple(base, &id, fg.opacity(0.12), corner, window, cx)
        };
        let mut el = base
            .flex()
            .items_center()
            .justify_center()
            .size(px(self.size.height()))
            .rounded(corner)
            .bg(bg)
            .text_color(fg)
            .when(self.variant == Outlined && !sel, |d| {
                d.border_1().border_color(if self.disabled {
                    c.on_surface.opacity(state::DISABLED_CONTAINER)
                } else {
                    c.outline
                })
            })
            .child(
                Icon::new(self.icon)
                    .size(px(self.size.icon_only()))
                    .color(fg),
            )
            .when_some(self.tooltip, |d, t| d.tooltip(Tooltip::text(t)));

        if self.disabled {
            el = el.cursor(CursorStyle::OperationNotAllowed);
        } else {
            el = focusable(el.cursor_pointer(), vec![], cx);
            if let Some(h) = self.on_click {
                el = el.on_click(move |e, w, cx| h(e, w, cx));
            }
        }
        el
    }
}
