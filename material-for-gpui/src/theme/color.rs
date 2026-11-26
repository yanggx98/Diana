use gpui::{Hsla, Rgba};
use material_colors::{color::Rgb, scheme::Scheme};

pub fn rgb_to_hsla(c: Rgb) -> Hsla {
    Rgba {
        r: c.red as f32 / 255.0,
        g: c.green as f32 / 255.0,
        b: c.blue as f32 / 255.0,
        a: 1.0,
    }
    .into()
}

macro_rules! color_scheme {
    ($($f:ident),* $(,)?) => {
        /// Material 3 color roles, converted to GPUI colors.
        #[derive(Clone, Debug)]
        pub struct ColorScheme { $(pub $f: Hsla),* }

        impl ColorScheme {
            pub fn from_scheme(s: &Scheme) -> Self {
                Self { $($f: rgb_to_hsla(s.$f)),* }
            }
        }
    };
}

color_scheme!(
    primary,
    on_primary,
    primary_container,
    on_primary_container,
    inverse_primary,
    secondary,
    on_secondary,
    secondary_container,
    on_secondary_container,
    tertiary,
    on_tertiary,
    tertiary_container,
    on_tertiary_container,
    error,
    on_error,
    error_container,
    on_error_container,
    surface_dim,
    surface,
    surface_bright,
    surface_container_lowest,
    surface_container_low,
    surface_container,
    surface_container_high,
    surface_container_highest,
    on_surface,
    on_surface_variant,
    outline,
    outline_variant,
    inverse_surface,
    inverse_on_surface,
    background,
    on_background,
    shadow,
    scrim,
    surface_tint,
);

/// Overlay `on` at `opacity` on top of `base` (Material "state layer").
pub fn state_layer(base: Hsla, on: Hsla, opacity: f32) -> Hsla {
    base.blend(on.opacity(opacity))
}

/// A surface level, resolved against the *current* theme when used, so it follows light / dark
/// and seed changes (unlike a stored color).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Surface {
    #[default]
    Surface,
    ContainerLowest,
    ContainerLow,
    Container,
    ContainerHigh,
    ContainerHighest,
}

impl Surface {
    pub fn color(self, c: &ColorScheme) -> Hsla {
        match self {
            Surface::Surface => c.surface,
            Surface::ContainerLowest => c.surface_container_lowest,
            Surface::ContainerLow => c.surface_container_low,
            Surface::Container => c.surface_container,
            Surface::ContainerHigh => c.surface_container_high,
            Surface::ContainerHighest => c.surface_container_highest,
        }
    }
}
