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
use crate::theme::{ActiveTheme, ColorScheme, TypographyExt, elevation, shape, state};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ButtonVariant {
    #[default]
    Filled,
    Tonal,
    Elevated,
    Outlined,
    Text,
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Material 3 common button.
///
/// By default it is the baseline button: a 40dp pill. Four options turn on the M3 Expressive
/// behaviour; all are opt-in, so existing buttons look the same:
/// - [`Button::size`]: five sizes, `Small` being the baseline one.
/// - [`Button::shape`]: `Round` or `Square`. Setting it also makes the corner morph toward
///   square while the button is pressed.
/// - [`Button::selected`]: makes it a toggle button (not for `Text`), with the toggle colors of
///   the spec; the app owns the state and flips it in `on_click`. With a shape set, a selected
///   toggle also swaps its resting shape (round <-> square).
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    variant: ButtonVariant,
    size: ButtonSize,
    shape: Option<ButtonShape>,
    selected: Option<bool>,
    icon: Option<IconName>,
    disabled: bool,
    on_click: Option<ClickHandler>,
    tooltip: Option<SharedString>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            variant: ButtonVariant::Filled,
            size: ButtonSize::Small,
            shape: None,
            selected: None,
            icon: None,
            disabled: false,
            on_click: None,
            tooltip: None,
        }
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }
    pub fn filled(self) -> Self {
        self.variant(ButtonVariant::Filled)
    }
    pub fn tonal(self) -> Self {
        self.variant(ButtonVariant::Tonal)
    }
    pub fn elevated(self) -> Self {
        self.variant(ButtonVariant::Elevated)
    }
    pub fn outlined(self) -> Self {
        self.variant(ButtonVariant::Outlined)
    }
    pub fn text(self) -> Self {
        self.variant(ButtonVariant::Text)
    }

    /// One of the five sizes (default `Small`, 40dp high).
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// `Round` or `Square`, and turns on the pressed-shape morph. Without it the button is a
    /// plain pill that does not change shape.
    pub fn shape(mut self, shape: ButtonShape) -> Self {
        self.shape = Some(shape);
        self
    }

    /// Makes this a toggle button, currently `selected` or not. Ignored for `Text` buttons.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    pub fn tooltip(mut self, t: impl Into<SharedString>) -> Self {
        self.tooltip = Some(t.into());
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

/// Container and content colors. A toggle button (`selected` is `Some`) uses the toggle table of
/// the spec; `Text` buttons cannot toggle.
fn colors(variant: ButtonVariant, selected: Option<bool>, c: &ColorScheme) -> (Hsla, Hsla) {
    use ButtonVariant::*;
    match (variant, selected) {
        (Filled, None | Some(true)) => (c.primary, c.on_primary),
        (Filled, Some(false)) => (c.surface_container, c.on_surface_variant),
        (Tonal, None | Some(false)) => (c.secondary_container, c.on_secondary_container),
        (Tonal, Some(true)) => (c.secondary, c.on_secondary),
        (Elevated, None | Some(false)) => (c.surface_container_low, c.primary),
        (Elevated, Some(true)) => (c.primary, c.on_primary),
        (Outlined, None) => (transparent_black(), c.primary),
        (Outlined, Some(false)) => (transparent_black(), c.on_surface_variant),
        (Outlined, Some(true)) => (c.inverse_surface, c.inverse_on_surface),
        (Text, _) => (transparent_black(), c.primary),
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        // a Text button has no toggle state
        let selected = self
            .selected
            .filter(|_| self.variant != ButtonVariant::Text);
        let (bg, fg) = colors(self.variant, selected, &c);
        let (bg, fg) = if self.disabled {
            let bg = match self.variant {
                ButtonVariant::Outlined | ButtonVariant::Text => transparent_black(),
                _ => c.on_surface.opacity(state::DISABLED_CONTAINER),
            };
            (bg, c.on_surface.opacity(state::DISABLED_CONTENT))
        } else {
            (bg, fg)
        };

        let has_icon = self.icon.is_some();
        let content = self.size.content();
        let id = self.id.clone();

        // The corner: a plain pill unless a shape was asked for, then it follows the shape and
        // shrinks while pressed.
        let corner = match self.shape {
            None => shape::FULL,
            Some(requested) => {
                let pressed = !self.disabled && is_pressed(&id, window, cx);
                let target = corner_target(self.size, resting_shape(requested, selected), pressed);
                px(transition(
                    (id.clone(), "corner"),
                    target,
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
        let outlined_border = self.variant == ButtonVariant::Outlined && selected != Some(true);
        let elevated = self.variant == ButtonVariant::Elevated && selected != Some(true);
        let mut el = base
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(content.gap))
            .h(px(self.size.height()))
            .pl(px(if has_icon {
                content.pad_with_icon()
            } else {
                content.pad
            }))
            .pr(px(content.pad))
            .rounded(corner)
            .bg(bg)
            .text_color(fg)
            .type_style(content.text)
            .when(outlined_border, |d| {
                d.border_1().border_color(if self.disabled {
                    c.on_surface.opacity(state::DISABLED_CONTAINER)
                } else {
                    c.outline
                })
            })
            .when(elevated && !self.disabled, |d| {
                d.shadow(elevation(1, c.shadow))
            })
            .when_some(self.icon, |d, name| {
                d.child(Icon::new(name).size(px(content.icon)).color(fg))
            })
            .child(self.label)
            .when_some(self.tooltip, |d, t| d.tooltip(Tooltip::text(t)));

        if self.disabled {
            el = el.cursor(CursorStyle::OperationNotAllowed);
        } else {
            let shadows = if elevated {
                elevation(1, c.shadow)
            } else {
                vec![]
            };
            el = focusable(el.cursor_pointer(), shadows, cx);
            if let Some(h) = self.on_click {
                el = el.on_click(move |e, w, cx| h(e, w, cx));
            }
        }
        el
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Theme, ThemeMode};

    fn scheme() -> ColorScheme {
        Theme::from_seed(0x6750A4, ThemeMode::Light).colors
    }

    #[test]
    fn a_plain_button_keeps_the_baseline_colors() {
        let c = scheme();
        assert_eq!(
            colors(ButtonVariant::Filled, None, &c),
            (c.primary, c.on_primary)
        );
        assert_eq!(
            colors(ButtonVariant::Tonal, None, &c),
            (c.secondary_container, c.on_secondary_container)
        );
        assert_eq!(
            colors(ButtonVariant::Elevated, None, &c),
            (c.surface_container_low, c.primary)
        );
        assert_eq!(colors(ButtonVariant::Outlined, None, &c).1, c.primary);
    }

    #[test]
    fn toggle_colors_follow_the_spec_table() {
        let c = scheme();
        let unselected = |v| colors(v, Some(false), &c);
        let selected = |v| colors(v, Some(true), &c);
        assert_eq!(
            unselected(ButtonVariant::Filled),
            (c.surface_container, c.on_surface_variant)
        );
        assert_eq!(selected(ButtonVariant::Filled), (c.primary, c.on_primary));
        assert_eq!(
            unselected(ButtonVariant::Tonal),
            (c.secondary_container, c.on_secondary_container)
        );
        assert_eq!(
            selected(ButtonVariant::Tonal),
            (c.secondary, c.on_secondary)
        );
        assert_eq!(
            unselected(ButtonVariant::Elevated),
            (c.surface_container_low, c.primary)
        );
        assert_eq!(selected(ButtonVariant::Elevated), (c.primary, c.on_primary));
        assert_eq!(unselected(ButtonVariant::Outlined).1, c.on_surface_variant);
        assert_eq!(
            selected(ButtonVariant::Outlined),
            (c.inverse_surface, c.inverse_on_surface)
        );
    }

    #[test]
    fn a_text_button_never_toggles() {
        let c = scheme();
        let plain = colors(ButtonVariant::Text, None, &c);
        assert_eq!(colors(ButtonVariant::Text, Some(true), &c), plain);
        assert_eq!(colors(ButtonVariant::Text, Some(false), &c), plain);
    }
}
