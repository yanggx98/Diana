use gpui::{App, IntoElement, WindowControlArea, div, prelude::*, px};
use material_for_gpui::{prelude::*, theme::ColorScheme};

/// Height of the custom title bar, in px.
pub const HEIGHT: f32 = 34.0;
const BUTTON_WIDTH: f32 = 46.0;

/// The title bar, drawn over the top of the window (the system one is hidden). It has no
/// background of its own, so whatever is under it shows through. The icon-and-name area drags the
/// window; the three buttons are reported to Windows as its minimize / maximize / close buttons,
/// which is what makes them work and brings up the snap layouts on the maximize button.
///
/// Place it as the last child of a `relative()` root so it paints on top.
pub fn title_bar(cx: &App) -> impl IntoElement {
    let c = cx.theme().colors.clone();
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(HEIGHT))
        .flex()
        .items_center()
        .child(
            div()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .pl(px(14.0))
                .window_control_area(WindowControlArea::Drag)
                .child(
                    Icon::new(IconName::Description)
                        .size(px(16.0))
                        .color(c.primary),
                )
                .child(
                    div()
                        .type_style(type_scale::LABEL_MEDIUM)
                        .text_color(c.on_surface_variant)
                        .child("Diana"),
                ),
        )
        .child(control(
            "window-min",
            IconName::Remove,
            WindowControlArea::Min,
            false,
            &c,
        ))
        .child(control(
            "window-max",
            IconName::CropSquare,
            WindowControlArea::Max,
            false,
            &c,
        ))
        .child(control(
            "window-close",
            IconName::Close,
            WindowControlArea::Close,
            true,
            &c,
        ))
}

fn control(
    id: &'static str,
    icon: IconName,
    area: WindowControlArea,
    is_close: bool,
    c: &ColorScheme,
) -> impl IntoElement {
    let hover_bg = if is_close {
        c.error
    } else {
        c.on_surface.opacity(state::HOVER)
    };
    let hover_fg = if is_close { c.on_error } else { c.on_surface };
    // An SVG keeps the color it was given, so the hover color is a second icon that is only
    // visible while the button is hovered; the normal one hides at the same time.
    div()
        .id(id)
        .group(id)
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .w(px(BUTTON_WIDTH))
        .h(px(HEIGHT))
        .window_control_area(area)
        .hover(move |s| s.bg(hover_bg))
        .child(
            div()
                .group_hover(id, |s| s.invisible())
                .child(Icon::new(icon).size(px(16.0)).color(c.on_surface_variant)),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right_0()
                .flex()
                .items_center()
                .justify_center()
                .invisible()
                .group_hover(id, |s| s.visible())
                .child(Icon::new(icon).size(px(16.0)).color(hover_fg)),
        )
}
