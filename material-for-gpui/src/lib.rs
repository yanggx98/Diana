//! Material You (Material Design 3) components for GPUI.
//!
//! ```ignore
//! Application::new().with_assets(material_for_gpui::Assets).run(|cx| {
//!     material_for_gpui::init(cx, 0x6750A4, ThemeMode::Light);
//!     // ...
//! });
//! ```

mod animation;
mod assets;
pub mod components;
mod interaction;
mod ripple;
pub mod theme;

pub use assets::Assets;

use std::time::Duration;

use gpui::{App, ElementId, Window};
use theme::{Theme, ThemeMode};

/// Animates a value towards `target` over `millis` ms with the Material "emphasized decelerate"
/// easing, and returns its current value; call it from `render` every frame.
///
/// Changing `target` midway continues from the current value. The first time `key` is seen the
/// value starts at `target`, so nothing animates on mount. `key` must be unique per animated
/// value.
pub fn animate_value(
    key: impl Into<ElementId>,
    target: f32,
    millis: u64,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    animation::transition(key, target, Duration::from_millis(millis), window, cx)
}

/// Install the global [`Theme`] generated from a seed color (`0xRRGGBB`).
pub fn init(cx: &mut App, seed: u32, mode: ThemeMode) {
    cx.set_global(Theme::from_seed(seed, mode));
    components::bind_keys(cx);
    interaction::init(cx);
}

pub mod prelude {
    pub use crate::components::*;
    pub use crate::theme::{
        ActiveTheme, Surface, Theme, ThemeMode, TypographyExt, Variant, elevation, shape, state,
        type_scale,
    };
}
