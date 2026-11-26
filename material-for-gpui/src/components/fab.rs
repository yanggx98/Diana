use gpui::{
    App, ClickEvent, ElementId, IntoElement, Pixels, RenderOnce, SharedString, Window, div,
    prelude::*, px,
};

use super::icon::{Icon, IconName};
use super::tooltip::Tooltip;
use crate::interaction::focusable;
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, TypographyExt, elevation, shape, type_scale};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FabSize {
    Small,
    #[default]
    Regular,
    Large,
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Floating action button. Add `.label(..)` for the extended variant.
#[derive(IntoElement)]
pub struct Fab {
    id: ElementId,
    icon: IconName,
    label: Option<SharedString>,
    size: FabSize,
    corner: Option<Pixels>,
    elevation: u8,
    on_click: Option<ClickHandler>,
    tooltip: Option<SharedString>,
}

impl Fab {
    pub fn new(id: impl Into<ElementId>, icon: IconName) -> Self {
        Self {
            id: id.into(),
            icon,
            label: None,
            size: FabSize::Regular,
            corner: None,
            elevation: 3,
            on_click: None,
            tooltip: None,
        }
    }
    /// Corner radius, replacing the one the size gives (`shape::MEDIUM` small, `shape::LARGE`
    /// regular and extended, `shape::EXTRA_LARGE` large).
    pub fn corner(mut self, corner: Pixels) -> Self {
        self.corner = Some(corner);
        self
    }
    /// Shadow level 0–5, `3` by default (the M3 resting FAB). M3's lowered FAB uses `1`;
    /// `0` draws no shadow.
    pub fn elevation(mut self, level: u8) -> Self {
        self.elevation = level;
        self
    }
    pub fn label(mut self, l: impl Into<SharedString>) -> Self {
        self.label = Some(l.into());
        self
    }
    pub fn tooltip(mut self, t: impl Into<SharedString>) -> Self {
        self.tooltip = Some(t.into());
        self
    }
    pub fn size(mut self, s: FabSize) -> Self {
        self.size = s;
        self
    }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for Fab {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let (bg, fg) = (c.primary_container, c.on_primary_container);
        let (dim, size_corner, icon_size) = match self.size {
            FabSize::Small => (40.0, shape::MEDIUM, 24.0),
            FabSize::Regular => (56.0, shape::LARGE, 24.0),
            FabSize::Large => (96.0, shape::EXTRA_LARGE, 36.0),
        };
        let elevation_level = self.elevation;
        let extended = self.label.is_some();
        let corner = self
            .corner
            .unwrap_or(if extended { shape::LARGE } else { size_corner });

        let id = self.id.clone();
        let mut el = ripple(div().id(self.id), &id, fg.opacity(0.12), corner, window, cx)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .h(px(dim))
            .map(|d| {
                if extended {
                    d.px(px(16.0)).rounded(corner)
                } else {
                    d.w(px(dim)).rounded(corner)
                }
            })
            .bg(bg)
            .text_color(fg)
            .shadow(elevation(self.elevation, c.shadow))
            .cursor_pointer()
            .child(Icon::new(self.icon).size(px(icon_size)).color(fg))
            .when_some(self.label, |d, l| {
                d.child(div().type_style(type_scale::LABEL_LARGE).child(l))
            })
            .when_some(self.tooltip, |d, t| d.tooltip(Tooltip::text(t)));
        el = focusable(el, elevation(elevation_level, c.shadow), cx);
        if let Some(h) = self.on_click {
            el = el.on_click(move |e, w, cx| h(e, w, cx));
        }
        el
    }
}
