use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

use gpui::SvgRenderer;
use latex_rust::{Color, Dim, MathFont, SvgOptions};

use super::{MAX_SOURCE, Preview, rasterize_svg};

const MAX_LINES: usize = 80;

static MATH_FONT: OnceLock<Result<MathFont, String>> = OnceLock::new();

fn font() -> Result<&'static MathFont, &'static str> {
    MATH_FONT
        .get_or_init(|| MathFont::stix_two_math().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|_| "math — math font unavailable")
}

pub(super) fn failure(source: &str) -> Option<&'static str> {
    if source.len() > MAX_SOURCE || source.lines().count() > MAX_LINES {
        return Some("math — formula too large");
    }
    None
}

pub(super) fn render(source: &str, dark: bool, svg: &SvgRenderer) -> Preview {
    let data = render_svg(source, dark)?;
    rasterize_svg(
        &data,
        svg,
        "math — invalid preview dimensions",
        "math — invalid preview",
    )
}

fn render_svg(source: &str, dark: bool) -> Result<String, &'static str> {
    if let Some(err) = failure(source) {
        return Err(err);
    }
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err("math — empty formula");
    }
    let font = font()?;
    let mut opts = SvgOptions::new();
    opts.font_size_pt = Dim::from_i64(20);
    opts.display = true;
    opts.color = if dark {
        Color::rgb(0xf4, 0xf4, 0xf5)
    } else {
        Color::rgb(0x27, 0x27, 0x2a)
    };
    let rendered = catch_unwind(AssertUnwindSafe(|| {
        latex_rust::latex_to_svg(trimmed, font, &opts)
    }))
    .map_err(|_| "math — could not render formula")?;
    rendered.map_err(|_| "math — syntax error")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn renders_latex_math_in_light_and_dark_themes() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for formula in [
            r"E = mc^2",
            r"\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}",
            r"\sum_{k=1}^{n} k = \frac{n(n+1)}{2}",
        ] {
            let light =
                render(formula, false, &renderer).unwrap_or_else(|e| panic!("{e}: {formula}"));
            let dark =
                render(formula, true, &renderer).unwrap_or_else(|e| panic!("{e}: {formula}"));
            assert!(
                light
                    .as_bytes(0)
                    .unwrap()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[3] > 0),
                "light empty: {formula}"
            );
            assert!(
                dark.as_bytes(0)
                    .unwrap()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[3] > 0),
                "dark empty: {formula}"
            );
        }
    }

    #[test]
    fn rejects_empty_invalid_and_oversized_formulas() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for formula in ["", "   ", r"\frac{1}", &"x".repeat(MAX_SOURCE + 1)] {
            assert!(render(formula, false, &renderer).is_err(), "{formula}");
        }
    }
}
