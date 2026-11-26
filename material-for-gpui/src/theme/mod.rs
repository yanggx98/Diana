mod color;
mod elevation;
mod shapes;
mod typography;

pub use color::*;
pub use elevation::*;
pub use shapes::*;
pub use typography::*;

use gpui::{App, Global};
use material_colors::{color::Rgb, theme::ThemeBuilder};

/// Which Material 3 color algorithm builds the scheme (`TonalSpot` is the default).
pub use material_colors::dynamic_color::Variant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThemeMode {
    Light,
    Dark,
}

/// Global Material You theme. Install with [`crate::init`], read with `cx.theme()`.
#[derive(Clone, Debug)]
pub struct Theme {
    pub mode: ThemeMode,
    pub seed: u32,
    pub variant: Variant,
    pub colors: ColorScheme,
}

impl Global for Theme {}

impl Theme {
    /// Build a theme from a seed color (`0xRRGGBB`) using the TonalSpot variant.
    pub fn from_seed(seed: u32, mode: ThemeMode) -> Self {
        Self::from_seed_variant(seed, mode, Variant::TonalSpot)
    }

    pub fn from_seed_variant(seed: u32, mode: ThemeMode, variant: Variant) -> Self {
        let source = Rgb {
            red: (seed >> 16) as u8,
            green: (seed >> 8) as u8,
            blue: seed as u8,
        };
        let t = ThemeBuilder::with_source(source).variant(variant).build();
        let scheme = match mode {
            ThemeMode::Light => &t.schemes.light,
            ThemeMode::Dark => &t.schemes.dark,
        };
        Self {
            mode,
            seed,
            variant,
            colors: ColorScheme::from_scheme(scheme),
        }
    }

    pub fn is_dark(&self) -> bool {
        self.mode == ThemeMode::Dark
    }

    /// The same seed and variant in the other mode.
    pub fn with_mode(&self, mode: ThemeMode) -> Self {
        Self::from_seed_variant(self.seed, mode, self.variant)
    }

    /// The same mode and variant from a different seed color.
    pub fn with_seed(&self, seed: u32) -> Self {
        Self::from_seed_variant(seed, self.mode, self.variant)
    }

    /// The same mode and seed with a different color algorithm.
    pub fn with_variant(&self, variant: Variant) -> Self {
        Self::from_seed_variant(self.seed, self.mode, variant)
    }
}

/// `cx.theme()` on `App` / `Context<T>`.
pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.global::<Theme>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Hsla, Rgba};

    /// WCAG relative luminance of an opaque color.
    fn luminance(c: Hsla) -> f32 {
        let c: Rgba = c.into();
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }

    /// WCAG contrast ratio, 1.0 – 21.0.
    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    /// Hand-picked seeds including awkward ones: saturated primaries, a very light yellow,
    /// neutrals, and pure black / white.
    const SEEDS: &[u32] = &[
        0x6750A4, // M3 baseline purple
        0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0x00FFFF, 0xFF00FF, // pure hues
        0xFFEB3B, // light yellow
        0x006A60, // teal
        0x808080, // grey
        0x000000, 0xFFFFFF, // extremes
    ];

    const VARIANTS: &[Variant] = &[
        Variant::TonalSpot,
        Variant::Vibrant,
        Variant::Expressive,
        Variant::Neutral,
    ];

    const TEXT: f32 = 4.5; // WCAG AA, normal text
    const UI: f32 = 3.0; // WCAG AA, UI components and graphics

    /// The (name, foreground, background, minimum contrast) pairs the components really draw.
    fn pairs(c: &ColorScheme) -> Vec<(String, Hsla, Hsla, f32)> {
        let containers = [
            ("surface", c.surface),
            ("surface_container_lowest", c.surface_container_lowest),
            ("surface_container_low", c.surface_container_low),
            ("surface_container", c.surface_container),
            ("surface_container_high", c.surface_container_high),
            ("surface_container_highest", c.surface_container_highest),
        ];
        let fixed: Vec<(&str, Hsla, Hsla, f32)> = vec![
            // role / on-role pairs
            ("on_primary / primary", c.on_primary, c.primary, TEXT),
            (
                "on_primary_container / primary_container",
                c.on_primary_container,
                c.primary_container,
                TEXT,
            ),
            (
                "on_secondary / secondary",
                c.on_secondary,
                c.secondary,
                TEXT,
            ),
            (
                "on_secondary_container / secondary_container",
                c.on_secondary_container,
                c.secondary_container,
                TEXT,
            ),
            (
                "on_tertiary_container / tertiary_container",
                c.on_tertiary_container,
                c.tertiary_container,
                TEXT,
            ),
            ("on_error / error", c.on_error, c.error, TEXT),
            (
                "on_error_container / error_container",
                c.on_error_container,
                c.error_container,
                TEXT,
            ),
            // snackbar / tooltip
            (
                "inverse_on_surface / inverse_surface",
                c.inverse_on_surface,
                c.inverse_surface,
                TEXT,
            ),
            (
                "inverse_primary / inverse_surface",
                c.inverse_primary,
                c.inverse_surface,
                TEXT,
            ),
            // a selected ListItem keeps `on_surface` text on a `secondary_container` fill
            (
                "on_surface / secondary_container (selected list item)",
                c.on_surface,
                c.secondary_container,
                TEXT,
            ),
            (
                "on_surface_variant / secondary_container (selected list item)",
                c.on_surface_variant,
                c.secondary_container,
                TEXT,
            ),
            // error text under a field, and the error underline / outline
            ("error / surface", c.error, c.surface, TEXT),
            (
                "error / surface_container_highest (error indicator)",
                c.error,
                c.surface_container_highest,
                UI,
            ),
            // non-text: borders, indicators, switch track edge
            ("outline / surface", c.outline, c.surface, UI),
            ("primary / surface (indicators)", c.primary, c.surface, UI),
            (
                "outline / surface_container_highest (switch off)",
                c.outline,
                c.surface_container_highest,
                UI,
            ),
            (
                "on_surface_variant / surface_container_highest (checkbox border)",
                c.on_surface_variant,
                c.surface_container_highest,
                UI,
            ),
            // the focus ring is `secondary` drawn on whatever is behind it
            (
                "secondary / surface (focus ring)",
                c.secondary,
                c.surface,
                UI,
            ),
            (
                "secondary / surface_container_high (focus ring)",
                c.secondary,
                c.surface_container_high,
                UI,
            ),
        ];
        let mut v: Vec<(String, Hsla, Hsla, f32)> = fixed
            .into_iter()
            .map(|(n, f, b, m)| (n.to_string(), f, b, m))
            .collect();
        // body text, secondary text and text buttons / tab labels on every container level
        for (name, bg) in containers {
            v.push((format!("on_surface / {name}"), c.on_surface, bg, TEXT));
            v.push((
                format!("on_surface_variant / {name}"),
                c.on_surface_variant,
                bg,
                TEXT,
            ));
            v.push((format!("primary / {name}"), c.primary, bg, TEXT));
        }
        v
    }

    #[test]
    fn text_and_ui_contrast_holds_for_every_seed_variant_and_mode() {
        let mut failures = Vec::new();
        for &variant in VARIANTS {
            for &seed in SEEDS {
                for mode in [ThemeMode::Light, ThemeMode::Dark] {
                    let theme = Theme::from_seed_variant(seed, mode, variant);
                    for (name, fg, bg, min) in pairs(&theme.colors) {
                        let ratio = contrast(fg, bg);
                        if ratio < min {
                            failures.push(format!(
                                "{variant:?} seed {seed:06X} {mode:?}: {name} = {ratio:.2} (< {min})"
                            ));
                        }
                    }
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{} low-contrast pairs:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    fn rgb(r: f32, g: f32, b: f32) -> Hsla {
        Rgba { r, g, b, a: 1.0 }.into()
    }

    #[test]
    fn contrast_function_matches_known_wcag_values() {
        let (black, white) = (rgb(0.0, 0.0, 0.0), rgb(1.0, 1.0, 1.0));
        assert!((contrast(black, white) - 21.0).abs() < 0.01);
        assert!((contrast(white, black) - 21.0).abs() < 0.01); // symmetric
        assert!((contrast(white, white) - 1.0).abs() < 1e-4);
        // #767676 on white is the classic "just passes AA" grey: 4.54
        let grey = rgb(
            0x76 as f32 / 255.0,
            0x76 as f32 / 255.0,
            0x76 as f32 / 255.0,
        );
        assert!(
            (contrast(grey, white) - 4.54).abs() < 0.02,
            "{}",
            contrast(grey, white)
        );
    }

    #[test]
    fn the_checked_pairs_would_catch_a_bad_scheme() {
        // swap two roles of a real scheme: text on its own background must then fail
        let mut scheme = Theme::from_seed(0x6750A4, ThemeMode::Light).colors;
        scheme.on_surface = scheme.surface; // invisible text
        let bad = pairs(&scheme)
            .into_iter()
            .filter(|(name, fg, bg, min)| {
                name.starts_with("on_surface /") && contrast(*fg, *bg) < *min
            })
            .count();
        assert!(
            bad >= 1,
            "the pair list should flag text equal to its background"
        );
        // and a real scheme has a meaningful number of pairs
        assert!(pairs(&scheme).len() >= 30);
    }

    #[test]
    fn with_mode_keeps_seed_and_variant() {
        let light = Theme::from_seed_variant(0x006A60, ThemeMode::Light, Variant::Vibrant);
        let dark = light.with_mode(ThemeMode::Dark);
        assert_eq!(dark.seed, 0x006A60);
        assert_eq!(dark.variant, Variant::Vibrant);
        assert!(dark.is_dark());
        // it is the dark scheme of the *same* variant, not the default one
        let expected = Theme::from_seed_variant(0x006A60, ThemeMode::Dark, Variant::Vibrant);
        assert_eq!(dark.colors.primary, expected.colors.primary);
        let default = Theme::from_seed(0x006A60, ThemeMode::Dark);
        assert_ne!(
            dark.colors.primary, default.colors.primary,
            "Vibrant should differ from TonalSpot"
        );
    }

    #[test]
    fn surface_levels_resolve_against_the_given_scheme() {
        let light = Theme::from_seed(0x6750A4, ThemeMode::Light).colors;
        let dark = Theme::from_seed(0x6750A4, ThemeMode::Dark).colors;
        assert_eq!(Surface::default().color(&light), light.surface);
        assert_eq!(
            Surface::ContainerHighest.color(&light),
            light.surface_container_highest
        );
        // the same level is a different color in the other mode: nothing is cached
        assert_ne!(
            Surface::ContainerHighest.color(&light),
            Surface::ContainerHighest.color(&dark)
        );
    }

    #[test]
    fn light_and_dark_schemes_differ() {
        let l = Theme::from_seed(0x6750A4, ThemeMode::Light);
        let d = Theme::from_seed(0x6750A4, ThemeMode::Dark);
        assert!(
            luminance(l.colors.surface) > 0.5,
            "light surface should be bright"
        );
        assert!(
            luminance(d.colors.surface) < 0.1,
            "dark surface should be dark"
        );
    }
}
