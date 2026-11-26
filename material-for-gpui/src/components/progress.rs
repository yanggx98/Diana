use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, App, IntoElement, RenderOnce, Window, div, prelude::*, px,
    relative,
};

use crate::theme::{ActiveTheme, shape};

/// Linear progress indicator. `value` in `0.0..=1.0`; `None` = indeterminate (animated).
#[derive(IntoElement)]
pub struct LinearProgress {
    value: Option<f32>,
}

impl LinearProgress {
    pub fn determinate(value: f32) -> Self {
        Self {
            value: Some(value.clamp(0.0, 1.0)),
        }
    }
    pub fn indeterminate() -> Self {
        Self { value: None }
    }
}

impl RenderOnce for LinearProgress {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let track = div()
            .relative()
            .w_full()
            .h(px(4.0))
            .overflow_hidden()
            .rounded(shape::FULL)
            .bg(c.secondary_container);

        match self.value {
            Some(v) => track.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .h_full()
                    .w(relative(v))
                    .rounded(shape::FULL)
                    .bg(c.primary),
            ),
            None => track.child(
                div()
                    .absolute()
                    .top_0()
                    .h_full()
                    .w(relative(0.35))
                    .rounded(shape::FULL)
                    .bg(c.primary)
                    .with_animation(
                        "indeterminate-progress",
                        Animation::new(Duration::from_millis(1600)).repeat(),
                        |d, t| d.left(relative(t * 1.35 - 0.35)),
                    ),
            ),
        }
    }
}
