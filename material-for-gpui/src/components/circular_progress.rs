use std::f32::consts::{PI, TAU};
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, App, IntoElement, PathBuilder, Pixels, RenderOnce,
    Transformation, Window, canvas, percentage, point, prelude::*, px, svg,
};

use crate::theme::ActiveTheme;

/// Circular progress indicator. `value` in `0.0..=1.0`; `None` = indeterminate (spinning).
/// The indeterminate variant needs [`crate::Assets`] registered.
#[derive(IntoElement)]
pub struct CircularProgress {
    value: Option<f32>,
    size: Pixels,
}

impl CircularProgress {
    pub fn determinate(value: f32) -> Self {
        Self {
            value: Some(value.clamp(0.0, 1.0)),
            size: px(48.0),
        }
    }
    pub fn indeterminate() -> Self {
        Self {
            value: None,
            size: px(48.0),
        }
    }
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for CircularProgress {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = cx.theme().colors.primary;
        let size = self.size;

        match self.value {
            None => svg()
                .path("progress/arc.svg")
                .size(size)
                .flex_none()
                .text_color(color)
                .with_animation(
                    "circular-indeterminate",
                    Animation::new(Duration::from_millis(1200)).repeat(),
                    |s, t| s.with_transformation(Transformation::rotate(percentage(t))),
                )
                .into_any_element(),
            Some(t) => canvas(
                |bounds, _, _| bounds,
                move |_, bounds, window, _| {
                    if t <= 0.0 {
                        return;
                    }
                    let stroke = f32::from(size) / 12.0;
                    let r = (f32::from(size) - stroke) / 2.0;
                    let c = bounds.center();
                    let top = point(c.x, c.y - px(r));
                    let mut pb = PathBuilder::stroke(px(stroke));
                    pb.move_to(top);
                    let radii = point(px(r), px(r));
                    if t >= 0.999 {
                        // a single arc can't draw a full circle: use two halves
                        pb.arc_to(radii, px(0.0), false, true, point(c.x, c.y + px(r)));
                        pb.arc_to(radii, px(0.0), false, true, top);
                    } else {
                        let a = t * TAU;
                        let end = point(c.x + px(r * a.sin()), c.y - px(r * a.cos()));
                        pb.arc_to(radii, px(0.0), a > PI, true, end);
                    }
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, color);
                    }
                },
            )
            .size(size)
            .flex_none()
            .into_any_element(),
        }
    }
}
