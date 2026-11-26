use gpui::{FontWeight, Pixels, Styled, px};

/// One entry of the Material 3 type scale.
#[derive(Clone, Copy, Debug)]
pub struct TypeStyle {
    pub size: Pixels,
    pub line_height: Pixels,
    pub weight: FontWeight,
}

const fn t(size: f32, lh: f32, w: f32) -> TypeStyle {
    TypeStyle {
        size: px(size),
        line_height: px(lh),
        weight: FontWeight(w),
    }
}

pub mod type_scale {
    use super::*;
    pub const DISPLAY_LARGE: TypeStyle = t(57.0, 64.0, 400.0);
    pub const DISPLAY_MEDIUM: TypeStyle = t(45.0, 52.0, 400.0);
    pub const DISPLAY_SMALL: TypeStyle = t(36.0, 44.0, 400.0);
    pub const HEADLINE_LARGE: TypeStyle = t(32.0, 40.0, 400.0);
    pub const HEADLINE_MEDIUM: TypeStyle = t(28.0, 36.0, 400.0);
    pub const HEADLINE_SMALL: TypeStyle = t(24.0, 32.0, 400.0);
    pub const TITLE_LARGE: TypeStyle = t(22.0, 28.0, 400.0);
    pub const TITLE_MEDIUM: TypeStyle = t(16.0, 24.0, 500.0);
    pub const TITLE_SMALL: TypeStyle = t(14.0, 20.0, 500.0);
    pub const BODY_LARGE: TypeStyle = t(16.0, 24.0, 400.0);
    pub const BODY_MEDIUM: TypeStyle = t(14.0, 20.0, 400.0);
    pub const BODY_SMALL: TypeStyle = t(12.0, 16.0, 400.0);
    pub const LABEL_LARGE: TypeStyle = t(14.0, 20.0, 500.0);
    pub const LABEL_MEDIUM: TypeStyle = t(12.0, 16.0, 500.0);
    pub const LABEL_SMALL: TypeStyle = t(11.0, 16.0, 500.0);
}

/// `div().type_style(type_scale::LABEL_LARGE)`
pub trait TypographyExt: Styled + Sized {
    fn type_style(self, s: TypeStyle) -> Self {
        self.text_size(s.size)
            .line_height(s.line_height)
            .font_weight(s.weight)
    }
}
impl<T: Styled> TypographyExt for T {}
