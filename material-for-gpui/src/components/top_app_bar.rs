use gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Window, div, prelude::*,
    px,
};
use smallvec::SmallVec;

use crate::theme::{ActiveTheme, TypographyExt, type_scale};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TopAppBarVariant {
    /// 64px, title next to the navigation icon.
    #[default]
    Small,
    /// 64px, title centered.
    CenterAligned,
    /// 112px, large title on a second row.
    Medium,
    /// 152px, larger title on a second row.
    Large,
}

/// Material 3 top app bar. Pass icon buttons through `.navigation(..)` and `.action(..)`.
#[derive(IntoElement)]
pub struct TopAppBar {
    title: SharedString,
    variant: TopAppBarVariant,
    navigation: Option<AnyElement>,
    actions: SmallVec<[AnyElement; 3]>,
    scrolled: bool,
}

impl TopAppBar {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            variant: TopAppBarVariant::Small,
            navigation: None,
            actions: SmallVec::new(),
            scrolled: false,
        }
    }
    pub fn variant(mut self, v: TopAppBarVariant) -> Self {
        self.variant = v;
        self
    }
    pub fn navigation(mut self, el: impl IntoElement) -> Self {
        self.navigation = Some(el.into_any_element());
        self
    }
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }
    /// Use the "on scroll" container color (`surface_container`).
    pub fn scrolled(mut self, s: bool) -> Self {
        self.scrolled = s;
        self
    }
}

impl RenderOnce for TopAppBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let bg = if self.scrolled {
            c.surface_container
        } else {
            c.surface
        };
        let stacked = matches!(
            self.variant,
            TopAppBarVariant::Medium | TopAppBarVariant::Large
        );
        let centered = self.variant == TopAppBarVariant::CenterAligned;

        let icons_row = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(64.0))
            .px(px(8.0))
            .gap(px(4.0))
            .text_color(c.on_surface_variant)
            .when_some(self.navigation, |d, n| d.child(n))
            .child(if stacked {
                div().flex_1().into_any_element()
            } else {
                div()
                    .flex_1()
                    .px(px(8.0))
                    .text_color(c.on_surface)
                    .type_style(type_scale::TITLE_LARGE)
                    .when(centered, |d| d.text_center())
                    .child(self.title.clone())
                    .into_any_element()
            })
            .children(self.actions);

        let mut root = div()
            .flex()
            .flex_col()
            .w_full()
            .bg(bg)
            .text_color(c.on_surface)
            .child(icons_row);
        if stacked {
            let (h, style) = if self.variant == TopAppBarVariant::Medium {
                (48.0, type_scale::HEADLINE_SMALL)
            } else {
                (88.0, type_scale::HEADLINE_MEDIUM)
            };
            root = root.child(
                div()
                    .flex()
                    .items_end()
                    .w_full()
                    .h(px(h))
                    .px(px(16.0))
                    .pb(px(24.0))
                    .type_style(style)
                    .child(self.title),
            );
        }
        root
    }
}
