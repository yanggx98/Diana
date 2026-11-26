use gpui::{BoxShadow, Hsla, point, px};

/// Material 3 elevation levels 0–5 as shadow stacks.
pub fn elevation(level: u8, shadow: Hsla) -> Vec<BoxShadow> {
    let (y, blur) = match level {
        0 => return vec![],
        1 => (1.0, 3.0),
        2 => (2.0, 6.0),
        3 => (4.0, 8.0),
        4 => (6.0, 10.0),
        _ => (8.0, 12.0),
    };
    vec![
        BoxShadow {
            color: shadow.opacity(0.30),
            offset: point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(0.),
        },
        BoxShadow {
            color: shadow.opacity(0.15),
            offset: point(px(0.), px(y + 1.0)),
            blur_radius: px(blur * 2.0),
            spread_radius: px(1.),
        },
    ]
}

/// State-layer opacities from the Material 3 spec.
pub mod state {
    pub const HOVER: f32 = 0.08;
    pub const FOCUS: f32 = 0.10;
    pub const PRESSED: f32 = 0.10;
    /// Opacity of the ripple color components pass to the ripple layer (≈ the pressed layer).
    pub const PRESSED_RIPPLE: f32 = 0.12;
    pub const DISABLED_CONTAINER: f32 = 0.12;
    pub const DISABLED_CONTENT: f32 = 0.38;
}
