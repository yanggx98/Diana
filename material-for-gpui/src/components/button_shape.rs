//! Shape and size options of Material 3 Expressive buttons and icon buttons.
//!
//! Round buttons are pills; square buttons have a corner that grows with the size. Both morph
//! toward square while pressed, and a toggle button swaps its resting shape when selected. The
//! heights and the three corner rows below are the values of the M3 button and icon button
//! specs (<https://m3.material.io/components/buttons/specs>); they fall on the shape scale.

use gpui::Pixels;

use crate::theme::{TypeStyle, shape, type_scale};

/// The five button sizes of M3 Expressive. `Small` is the baseline size and the default.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ButtonSize {
    ExtraSmall,
    #[default]
    Small,
    Medium,
    Large,
    ExtraLarge,
}

/// The two button shapes of M3 Expressive. `Round` is the default.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ButtonShape {
    #[default]
    Round,
    Square,
}

impl ButtonSize {
    pub const ALL: [ButtonSize; 5] = [
        ButtonSize::ExtraSmall,
        ButtonSize::Small,
        ButtonSize::Medium,
        ButtonSize::Large,
        ButtonSize::ExtraLarge,
    ];

    /// Container height in px (the width of a default-width icon button too).
    pub const fn height(self) -> f32 {
        match self {
            ButtonSize::ExtraSmall => 32.0,
            ButtonSize::Small => 40.0,
            ButtonSize::Medium => 56.0,
            ButtonSize::Large => 96.0,
            ButtonSize::ExtraLarge => 136.0,
        }
    }

    /// Corner radius of a square button at rest.
    pub const fn square_corner(self) -> Pixels {
        match self {
            ButtonSize::ExtraSmall | ButtonSize::Small => shape::MEDIUM,
            ButtonSize::Medium => shape::LARGE,
            ButtonSize::Large | ButtonSize::ExtraLarge => shape::EXTRA_LARGE,
        }
    }

    /// Corner radius while pressed, for round and square buttons alike.
    pub const fn pressed_corner(self) -> Pixels {
        match self {
            ButtonSize::ExtraSmall | ButtonSize::Small => shape::SMALL,
            ButtonSize::Medium => shape::MEDIUM,
            ButtonSize::Large | ButtonSize::ExtraLarge => shape::LARGE,
        }
    }

    /// Padding, icon size, icon gap and label style. `Small` is the baseline button and is exact.
    /// The other sizes follow the Expressive size ladder, but the spec shows their padding as an
    /// image, so those numbers are not confirmed against it.
    pub(crate) const fn content(self) -> Content {
        match self {
            ButtonSize::ExtraSmall => Content::new(12.0, 20.0, 4.0, type_scale::LABEL_LARGE),
            ButtonSize::Small => Content::new(24.0, 18.0, 8.0, type_scale::LABEL_LARGE),
            ButtonSize::Medium => Content::new(24.0, 24.0, 8.0, type_scale::TITLE_MEDIUM),
            ButtonSize::Large => Content::new(48.0, 32.0, 12.0, type_scale::HEADLINE_SMALL),
            ButtonSize::ExtraLarge => Content::new(64.0, 40.0, 16.0, type_scale::HEADLINE_LARGE),
        }
    }
}

impl ButtonSize {
    /// Icon size of an icon-only button. `Small` (24) is the baseline icon button; the others
    /// follow the size ladder and are not confirmed against the spec page.
    pub(crate) const fn icon_only(self) -> f32 {
        match self {
            ButtonSize::ExtraSmall => 20.0,
            ButtonSize::Small | ButtonSize::Medium => 24.0,
            ButtonSize::Large => 32.0,
            ButtonSize::ExtraLarge => 40.0,
        }
    }
}

impl ButtonShape {
    pub const fn flipped(self) -> Self {
        match self {
            ButtonShape::Round => ButtonShape::Square,
            ButtonShape::Square => ButtonShape::Round,
        }
    }
}

/// Measurements of a button's content.
#[derive(Clone, Copy)]
pub(crate) struct Content {
    /// Horizontal padding.
    pub pad: f32,
    pub icon: f32,
    pub gap: f32,
    pub text: TypeStyle,
}

impl Content {
    const fn new(pad: f32, icon: f32, gap: f32, text: TypeStyle) -> Self {
        Self {
            pad,
            icon,
            gap,
            text,
        }
    }

    /// Leading padding when the button starts with an icon: two thirds of the full padding
    /// (24 -> 16 on the baseline small button).
    pub fn pad_with_icon(&self) -> f32 {
        self.pad * 2.0 / 3.0
    }
}

/// The shape a button rests in: a selected toggle button takes the other shape.
pub(crate) fn resting_shape(shape: ButtonShape, selected: Option<bool>) -> ButtonShape {
    if selected == Some(true) {
        shape.flipped()
    } else {
        shape
    }
}

/// The corner radius, in px, a button of this size and shape should have now. A round button's
/// resting radius is half its height, which draws a pill and gives the pressed morph a start.
pub(crate) fn corner_target(size: ButtonSize, shape: ButtonShape, pressed: bool) -> f32 {
    if pressed {
        f32::from(size.pressed_corner())
    } else {
        match shape {
            ButtonShape::Round => size.height() / 2.0,
            ButtonShape::Square => f32::from(size.square_corner()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dp(p: Pixels) -> f32 {
        f32::from(p)
    }

    #[test]
    fn heights_follow_the_spec() {
        let h: Vec<f32> = ButtonSize::ALL.iter().map(|s| s.height()).collect();
        assert_eq!(h, [32.0, 40.0, 56.0, 96.0, 136.0]);
    }

    #[test]
    fn square_and_pressed_corners_follow_the_spec_table() {
        let square: Vec<f32> = ButtonSize::ALL
            .iter()
            .map(|s| dp(s.square_corner()))
            .collect();
        let pressed: Vec<f32> = ButtonSize::ALL
            .iter()
            .map(|s| dp(s.pressed_corner()))
            .collect();
        assert_eq!(square, [12.0, 12.0, 16.0, 28.0, 28.0]);
        assert_eq!(pressed, [8.0, 8.0, 12.0, 16.0, 16.0]);
    }

    #[test]
    fn pressing_always_makes_the_corner_smaller_never_bigger() {
        for size in ButtonSize::ALL {
            for shape in [ButtonShape::Round, ButtonShape::Square] {
                let rest = corner_target(size, shape, false);
                let down = corner_target(size, shape, true);
                assert!(down < rest, "{size:?} {shape:?}: {down} !< {rest}");
            }
        }
    }

    #[test]
    fn a_round_button_rests_as_a_pill_and_a_square_one_does_not() {
        for size in ButtonSize::ALL {
            assert_eq!(
                corner_target(size, ButtonShape::Round, false),
                size.height() / 2.0
            );
            assert!(corner_target(size, ButtonShape::Square, false) < size.height() / 2.0);
        }
    }

    #[test]
    fn a_selected_toggle_swaps_shape_and_a_plain_button_keeps_it() {
        assert_eq!(resting_shape(ButtonShape::Round, None), ButtonShape::Round);
        assert_eq!(
            resting_shape(ButtonShape::Round, Some(false)),
            ButtonShape::Round
        );
        assert_eq!(
            resting_shape(ButtonShape::Round, Some(true)),
            ButtonShape::Square
        );
        assert_eq!(
            resting_shape(ButtonShape::Square, Some(true)),
            ButtonShape::Round
        );
        assert_eq!(
            resting_shape(ButtonShape::Square, Some(false)),
            ButtonShape::Square
        );
    }

    #[test]
    fn the_default_is_the_baseline_small_round_button() {
        assert_eq!(ButtonSize::default(), ButtonSize::Small);
        assert_eq!(ButtonShape::default(), ButtonShape::Round);
        let c = ButtonSize::Small.content();
        assert_eq!((c.pad, c.icon, c.gap), (24.0, 18.0, 8.0));
        assert_eq!(c.pad_with_icon(), 16.0);
    }

    #[test]
    fn content_grows_with_the_size() {
        // The baseline small button keeps its 18px icon, which is smaller than the 20px of the
        // Expressive extra small one, so the check starts at medium.
        let bigger = |f: fn(ButtonSize) -> f32| {
            f(ButtonSize::Medium) <= f(ButtonSize::Large)
                && f(ButtonSize::Large) <= f(ButtonSize::ExtraLarge)
        };
        assert!(bigger(|s| s.content().icon));
        assert!(bigger(|s| s.content().pad));
        assert!(bigger(|s| s.content().gap));
        assert!(bigger(|s| s.icon_only()));
        assert!(bigger(|s| s.height()));
    }

    #[test]
    fn the_baseline_icon_button_is_unchanged() {
        assert_eq!(ButtonSize::Small.height(), 40.0);
        assert_eq!(ButtonSize::Small.icon_only(), 24.0);
    }
}
