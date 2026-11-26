use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, CursorStyle, ElementId, IntoElement, KeyDownEvent, MouseButton,
    RenderOnce, SharedString, Window, deferred, div, prelude::*, px,
};

use super::icon::{Icon, IconName};
use crate::animation::{duration, transition_from};
use crate::interaction::{focusable, overlay_focus, overlay_scope, set_keyboard};
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, TypographyExt, elevation, shape, state, type_scale};

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
type DismissHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// One row of a [`Menu`].
pub struct MenuItem {
    id: ElementId,
    label: SharedString,
    icon: Option<IconName>,
    trailing: Option<SharedString>,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl MenuItem {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            trailing: None,
            disabled: false,
            on_click: None,
        }
    }
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Trailing text, e.g. a shortcut hint like `Ctrl+C`.
    pub fn trailing(mut self, text: impl Into<SharedString>) -> Self {
        self.trailing = Some(text.into());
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

    fn render(self, window: &mut Window, cx: &mut App) -> AnyElement {
        let c = cx.theme().colors.clone();
        let (fg, icon_fg, trail_fg) = if self.disabled {
            let d = c.on_surface.opacity(state::DISABLED_CONTENT);
            (d, d, d)
        } else {
            (c.on_surface, c.on_surface_variant, c.on_surface_variant)
        };

        let id = self.id.clone();
        let root = div().id(self.id);
        let root = if self.disabled {
            root
        } else {
            ripple(root, &id, c.on_surface.opacity(0.12), px(0.0), window, cx)
        };
        let mut el = root
            .flex()
            .items_center()
            .gap(px(12.0))
            .h(px(48.0))
            .px(px(12.0))
            .text_color(fg)
            .type_style(type_scale::LABEL_LARGE)
            .when_some(self.icon, |d, i| {
                d.child(Icon::new(i).size(px(24.0)).color(icon_fg))
            })
            .child(div().flex_1().child(self.label))
            .when_some(self.trailing, |d, t| {
                d.child(
                    div()
                        .text_color(trail_fg)
                        .type_style(type_scale::LABEL_LARGE)
                        .child(t),
                )
            });

        if self.disabled {
            el = el.cursor(CursorStyle::OperationNotAllowed);
        } else {
            el = focusable(el.cursor_pointer(), vec![], cx);
            if let Some(h) = self.on_click {
                el = el.on_click(move |e, w, cx| h(e, w, cx));
            }
        }
        el.into_any_element()
    }
}

enum Entry {
    Item(MenuItem),
    Divider,
}

/// Material 3 menu.
///
/// Place it as a child of a `relative()` element that wraps the trigger; it is drawn
/// above everything else, just below that element. Render it only while it is open (enter
/// animation only), or always render it and drive it with [`Menu::open`] (enter and exit
/// animation). Close it from `on_dismiss` (outside click or `Esc`) and from each item's
/// `on_click`.
///
/// Keyboard: focus moves into the menu when it opens; `↑` / `↓` move between items, `Enter` /
/// `Space` activate one.
#[derive(IntoElement)]
pub struct Menu {
    entries: Vec<Entry>,
    on_dismiss: Option<DismissHandler>,
    offset: f32,
    open: bool,
    width: Option<f32>,
}

impl Menu {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            on_dismiss: None,
            offset: 4.0,
            open: true,
            width: None,
        }
    }
    /// Fixed width in px (default: 112–280px depending on content).
    pub fn width(mut self, px: f32) -> Self {
        self.width = Some(px);
        self
    }
    /// Show or hide with animation (default `true`).
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    pub fn item(mut self, item: MenuItem) -> Self {
        self.entries.push(Entry::Item(item));
        self
    }
    /// Add several items at once.
    pub fn items(mut self, items: impl IntoIterator<Item = MenuItem>) -> Self {
        self.entries.extend(items.into_iter().map(Entry::Item));
        self
    }
    pub fn divider(mut self) -> Self {
        self.entries.push(Entry::Divider);
        self
    }
    /// Gap between the anchor's bottom edge and the menu.
    pub fn offset(mut self, px: f32) -> Self {
        self.offset = px;
        self
    }
    pub fn on_dismiss(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(f));
        self
    }
}

impl Default for Menu {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for Menu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        // Fade while sliding 8px into place; reversed on close.
        let p = transition_from(
            "menu-anim",
            0.0,
            if self.open { 1.0 } else { 0.0 },
            duration::SHORT,
            window,
            cx,
        );
        if !self.open && p < 0.005 {
            return div().into_any_element();
        }
        let focus = overlay_focus("menu-focus", self.open, window, cx);
        let on_dismiss = self.on_dismiss;
        let outside_dismiss = on_dismiss.clone();

        let rows: Vec<AnyElement> = self
            .entries
            .into_iter()
            .map(|e| match e {
                Entry::Item(i) => i.render(window, cx),
                Entry::Divider => div()
                    .w_full()
                    .h(px(1.0))
                    .my(px(8.0))
                    .bg(c.outline_variant)
                    .into_any_element(),
            })
            .collect();

        let menu = div()
            .absolute()
            .top_full()
            .left_0()
            .mt(px(self.offset - (1.0 - p) * 8.0))
            .opacity(p)
            .flex()
            .flex_col()
            .map(|d| match self.width {
                Some(w) => d.w(px(w)),
                None => d.min_w(px(112.0)).max_w(px(280.0)),
            })
            .py(px(8.0))
            .rounded(shape::EXTRA_SMALL)
            .bg(c.surface_container)
            .shadow(elevation(2, c.shadow))
            .occlude()
            .on_mouse_down_out(move |_, w, cx| {
                if let Some(f) = &outside_dismiss {
                    f(w, cx);
                }
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // ↑ / ↓ walk the items (they are the tab stops inside the menu)
            .on_key_down(|ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "down" => window.focus_next(),
                    "up" => window.focus_prev(),
                    _ => return,
                }
                set_keyboard(cx, true);
                cx.stop_propagation();
            })
            .children(rows);

        // Esc closes; Tab is deliberately not trapped (Tab leaves a menu).
        deferred(overlay_scope(menu, &focus, false, on_dismiss))
            .with_priority(5)
            .into_any_element()
    }
}
