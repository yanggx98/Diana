use gpui::{
    AnyElement, App, ClickEvent, ElementId, IntoElement, ParentElement, RenderOnce, Window, div,
    prelude::*, px,
};
use smallvec::SmallVec;

use crate::interaction::focusable;
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, elevation, shape};

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CardVariant {
    #[default]
    Filled,
    Elevated,
    Outlined,
}

/// Material 3 card container. Add content with `.child(...)`.
///
/// Give it an `id` and an `on_click` to make it interactive (ripple, hover, focus ring).
#[derive(IntoElement)]
pub struct Card {
    id: Option<ElementId>,
    variant: CardVariant,
    on_click: Option<ClickHandler>,
    children: SmallVec<[AnyElement; 2]>,
}

impl Card {
    pub fn new() -> Self {
        Self {
            id: None,
            variant: CardVariant::Filled,
            on_click: None,
            children: SmallVec::new(),
        }
    }
    pub fn variant(mut self, v: CardVariant) -> Self {
        self.variant = v;
        self
    }
    pub fn filled(self) -> Self {
        self.variant(CardVariant::Filled)
    }
    pub fn elevated(self) -> Self {
        self.variant(CardVariant::Elevated)
    }
    pub fn outlined(self) -> Self {
        self.variant(CardVariant::Outlined)
    }

    /// Needed for interactivity (ripple / focus state is keyed by it).
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }
    /// Makes the card clickable (also requires [`Card::id`]).
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl Default for Card {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

impl RenderOnce for Card {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let interactive = self.id.is_some() && self.on_click.is_some();
        let id = self.id.unwrap_or_else(|| ElementId::Name("card".into()));

        let base = div().id(id.clone());
        let base = if interactive {
            ripple(
                base,
                &id,
                c.on_surface.opacity(0.12),
                shape::MEDIUM,
                window,
                cx,
            )
        } else {
            base
        };
        let shadows = if self.variant == CardVariant::Elevated {
            elevation(1, c.shadow)
        } else {
            vec![]
        };

        let mut el = base
            .flex()
            .flex_col()
            .p(px(16.0))
            .rounded(shape::MEDIUM)
            .text_color(c.on_surface)
            .map(|d| match self.variant {
                CardVariant::Filled => d.bg(c.surface_container_highest),
                CardVariant::Elevated => d.bg(c.surface_container_low).shadow(shadows.clone()),
                CardVariant::Outlined => d.bg(c.surface).border_1().border_color(c.outline_variant),
            })
            .children(self.children);

        if interactive {
            el = focusable(el.cursor_pointer(), shadows, cx);
            if let Some(h) = self.on_click {
                el = el.on_click(move |e, w, cx| h(e, w, cx));
            }
        }
        el
    }
}
