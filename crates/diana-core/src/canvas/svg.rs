//! Single-file standalone SVG 1.1 encoder and safe round-trip parser for [`CanvasDoc`].
//!
//! Every exported SVG embeds the lossless [`CanvasDoc`] JSON inside
//! `<metadata id="diana-canvas-v1"><![CDATA[...]]></metadata>` alongside pure standard SVG vector
//! primitives so any external Markdown viewer renders it identically while Diana can reopen it for
//! lossless editing.

use std::fmt::Write as _;

use super::{
    ArrowHead, CanvasColor, CanvasDoc, CanvasElement, CanvasError, ElementKind, FillStyle,
    HIGHLIGHTER_OPACITY, HIGHLIGHTER_WIDTH_MULTIPLIER, MAX_SVG_BYTES, SHAPE_LABEL_FONT_SIZE,
    StrokeBrush, StrokeFeel, TextAlign,
    geometry::{
        RectF, StrokePass, Vec2, arrowhead_geometry, build_brush_geometry,
        connector_trimmed_endpoints, doc_bounds, element_bounds, element_fill_polygon,
        element_stroke_passes, generate_fill_geometry, sketch_diamond_passes,
        sketch_ellipse_passes, sketch_filled_arrowhead_polygon, sketch_line_passes,
        sketch_open_arrowhead_passes, sketch_rect_passes, smooth_freehand_curves,
    },
};

/// `<metadata id="...">` identifier marking a Diana-editable canvas SVG.
pub const METADATA_ID: &str = "diana-canvas-v1";
/// Padding (px) added on every side of the exported `viewBox`.
pub const VIEWBOX_PADDING: f32 = 24.0;
/// Default exported SVG width (px) for an empty canvas.
pub const EMPTY_WIDTH: f32 = 320.0;
/// Default exported SVG height (px) for an empty canvas.
pub const EMPTY_HEIGHT: f32 = 200.0;
/// Cross-platform sans-serif font stack declared on exported `<text>` elements.
pub const SVG_FONT_FAMILY: &str =
    r#"system-ui, -apple-system, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif"#;

/// Fast lightweight check for whether `svg` appears to be a safe Diana-editable canvas SVG.
pub fn is_canvas_svg(svg: &str) -> bool {
    if svg.len() > MAX_SVG_BYTES || find_unsafe_tag(svg).is_some() || !contains_svg_root(svg) {
        return false;
    }
    extract_metadata_payload(svg).is_some()
}

/// Serializes `doc` into a standalone SVG 1.1 document with embedded lossless metadata.
///
/// `dark` controls which semantic color theme (`light` vs `dark`) is baked into the visible SVG
/// presentation attributes (the embedded metadata preserves the semantic color IDs losslessly).
pub fn to_svg(doc: &CanvasDoc, dark: bool) -> Result<String, CanvasError> {
    to_svg_with_style(doc, doc.stroke_feel, StrokeBrush::Default, dark)
}

/// Serializes `doc` into a standalone SVG 1.1 document using an explicit [`StrokeFeel`] override
/// for the visible vector paths while preserving `doc`'s lossless metadata.
pub fn to_svg_with_feel(
    doc: &CanvasDoc,
    feel: StrokeFeel,
    dark: bool,
) -> Result<String, CanvasError> {
    to_svg_with_style(doc, feel, StrokeBrush::Default, dark)
}

/// Serializes `doc` into a standalone SVG 1.1 document using explicit [`StrokeFeel`] and
/// [`StrokeBrush`] overrides for the visible vector paths while preserving `doc`'s metadata.
pub fn to_svg_with_style(
    doc: &CanvasDoc,
    feel: StrokeFeel,
    brush: StrokeBrush,
    dark: bool,
) -> Result<String, CanvasError> {
    doc.validate()?;

    let (vx, vy, vw, vh) = match doc_bounds(doc) {
        Some(b) => (
            b.x - VIEWBOX_PADDING,
            b.y - VIEWBOX_PADDING,
            (b.w + VIEWBOX_PADDING * 2.0).max(1.0),
            (b.h + VIEWBOX_PADDING * 2.0).max(1.0),
        ),
        None => (0.0, 0.0, EMPTY_WIDTH, EMPTY_HEIGHT),
    };

    let raw_json = serde_json::to_string(doc)?;
    // Escaping `<` and `>` inside JSON string literals via standard JSON `\u003c`/`\u003e`
    // guarantees neither `]]>` nor any XML/HTML tag sequence can ever appear inside CDATA,
    // while `serde_json::from_str` decodes them back losslessly.
    let safe_json = raw_json.replace('<', r"\u003c").replace('>', r"\u003e");

    let mut out = String::with_capacity(raw_json.len() + doc.elements.len() * 256 + 512);
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}" width="{}" height="{}">"#,
        fmt_num(vx),
        fmt_num(vy),
        fmt_num(vw),
        fmt_num(vh),
        fmt_num(vw),
        fmt_num(vh),
    );
    let _ = writeln!(
        out,
        r#"<metadata id="{METADATA_ID}"><![CDATA[{safe_json}]]></metadata>"#,
    );

    // Emit <defs> clip paths for elements using patterned/textured fills or whiteboard cards.
    let mut has_defs = false;
    for (idx, el) in doc.elements.iter().enumerate() {
        if (el.kind.is_fillable() && is_textured_fill(el.style.fill)) || el.kind.is_card() {
            if !has_defs {
                out.push_str("<defs>\n");
                has_defs = true;
            }
            let _ = write!(out, r#"<clipPath id="clip-{idx}-{}">"#, el.id);
            write_shape_clip_primitive(&mut out, &el.kind);
            out.push_str("</clipPath>\n");
        }
    }
    if has_defs {
        out.push_str("</defs>\n");
    }

    if let Some(bg_hex) = doc.background.fill_hex(dark) {
        let _ = writeln!(
            out,
            r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{bg_hex}"/>"#,
            fmt_num(vx),
            fmt_num(vy),
            fmt_num(vw),
            fmt_num(vh),
        );
    }

    for (idx, el) in doc.elements.iter().enumerate() {
        render_element(&mut out, el, idx, feel, brush, dark);
    }

    out.push_str("</svg>\n");

    if out.len() > MAX_SVG_BYTES {
        return Err(CanvasError::TooLarge {
            bytes: out.len(),
            limit: MAX_SVG_BYTES,
        });
    }
    Ok(out)
}

/// Parses and validates a [`CanvasDoc`] from a Diana canvas SVG string.
///
/// Rejects oversized files, unsafe SVG tags (`<script>`, `<foreignObject>`, `<image>`,
/// `<feImage>`), plain SVGs without `diana-canvas-v1` metadata, unsupported versions, and
/// documents exceeding element/point resource limits.
pub fn from_svg(svg: &str) -> Result<CanvasDoc, CanvasError> {
    if svg.len() > MAX_SVG_BYTES {
        return Err(CanvasError::TooLarge {
            bytes: svg.len(),
            limit: MAX_SVG_BYTES,
        });
    }
    if let Some(tag) = find_unsafe_tag(svg) {
        return Err(CanvasError::UnsafeSvg(format!("<{tag}> is not allowed")));
    }
    if !contains_svg_root(svg) {
        return Err(CanvasError::InvalidSvg(
            "missing <svg> root element".to_owned(),
        ));
    }
    let json = extract_metadata_payload(svg).ok_or(CanvasError::MissingMetadata)?;
    let mut doc: CanvasDoc = serde_json::from_str(&json)?;
    doc.validate()?;
    for el in &mut doc.elements {
        el.style.opacity = el.style.clamped_opacity();
    }
    Ok(doc)
}

fn is_textured_fill(fill: FillStyle) -> bool {
    matches!(
        fill,
        FillStyle::Hatch
            | FillStyle::CrossHatch
            | FillStyle::Dots
            | FillStyle::Zigzag
            | FillStyle::Marker
    )
}

fn write_shape_clip_primitive(out: &mut String, kind: &ElementKind) {
    match kind {
        ElementKind::Rect {
            origin,
            size,
            radius,
        } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let rad = radius.px().min(r.w * 0.5).min(r.h * 0.5).max(0.0);
            if rad > 0.0 {
                let _ = write!(
                    out,
                    r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" ry="{}"/>"#,
                    fmt_num(r.x),
                    fmt_num(r.y),
                    fmt_num(r.w),
                    fmt_num(r.h),
                    fmt_num(rad),
                    fmt_num(rad),
                );
            } else {
                let _ = write!(
                    out,
                    r#"<rect x="{}" y="{}" width="{}" height="{}"/>"#,
                    fmt_num(r.x),
                    fmt_num(r.y),
                    fmt_num(r.w),
                    fmt_num(r.h),
                );
            }
        }
        ElementKind::Ellipse { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let c = r.center();
            let _ = write!(
                out,
                r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}"/>"#,
                fmt_num(c.x),
                fmt_num(c.y),
                fmt_num(r.w * 0.5),
                fmt_num(r.h * 0.5),
            );
        }
        ElementKind::Diamond { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let pts = diamond_points_attr(r);
            let _ = write!(out, r#"<polygon points="{pts}"/>"#);
        }
        ElementKind::NoteCard { origin, size, .. } | ElementKind::TextCard { origin, size, .. } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let rad = 10.0_f32.min(r.w * 0.5).min(r.h * 0.5);
            let _ = write!(
                out,
                r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" ry="{}"/>"#,
                fmt_num(r.x),
                fmt_num(r.y),
                fmt_num(r.w),
                fmt_num(r.h),
                fmt_num(rad),
                fmt_num(rad),
            );
        }
        _ => {}
    }
}

fn render_element(
    out: &mut String,
    el: &CanvasElement,
    idx: usize,
    feel: StrokeFeel,
    brush: StrokeBrush,
    dark: bool,
) {
    let opacity = el.style.clamped_opacity();
    let wrap_opacity = opacity < 0.999;
    if wrap_opacity {
        let _ = writeln!(out, r#"<g opacity="{}">"#, fmt_alpha(opacity));
    }

    let stroke_rgba = el.style.stroke.stroke_rgba(dark);
    let stroke_hex = stroke_rgba.to_hex();
    let sw = el.style.stroke_width.px();
    let dash_attr = match el.style.stroke_style.dash_pattern() {
        Some((dash, gap)) => format!(r#" stroke-dasharray="{} {}""#, fmt_num(dash), fmt_num(gap)),
        None => String::new(),
    };

    // 1. Fill layer for fillable closed shapes
    if el.kind.is_fillable() {
        render_fill(out, el, idx, feel, dark, &stroke_hex);
    }

    // 2. Stroke / primary primitive layer
    match &el.kind {
        ElementKind::Rect {
            origin,
            size,
            radius,
        } => {
            if brush != StrokeBrush::Default {
                let passes = element_stroke_passes(el, feel);
                write_brushed_stroke_passes(out, &passes, &stroke_hex, sw, brush, el.id, dark);
            } else {
                let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
                match feel {
                    StrokeFeel::Crisp => {
                        let rad = radius.px().min(r.w * 0.5).min(r.h * 0.5).max(0.0);
                        if rad > 0.0 {
                            let _ = writeln!(
                                out,
                                r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" ry="{}" fill="none" stroke="{stroke_hex}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"{dash_attr}/>"#,
                                fmt_num(r.x),
                                fmt_num(r.y),
                                fmt_num(r.w),
                                fmt_num(r.h),
                                fmt_num(rad),
                                fmt_num(rad),
                                fmt_num(sw),
                            );
                        } else {
                            let _ = writeln!(
                                out,
                                r#"<rect x="{}" y="{}" width="{}" height="{}" fill="none" stroke="{stroke_hex}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"{dash_attr}/>"#,
                                fmt_num(r.x),
                                fmt_num(r.y),
                                fmt_num(r.w),
                                fmt_num(r.h),
                                fmt_num(sw),
                            );
                        }
                    }
                    StrokeFeel::Sketch => {
                        let passes = sketch_rect_passes(*origin, *size, *radius, el.id);
                        write_stroke_passes(
                            out,
                            &passes,
                            &stroke_hex,
                            sw,
                            &dash_attr,
                            el.style.stroke_style.dash_pattern().is_some(),
                        );
                    }
                }
            }
        }
        ElementKind::Ellipse { origin, size } => {
            if brush != StrokeBrush::Default {
                let passes = element_stroke_passes(el, feel);
                write_brushed_stroke_passes(out, &passes, &stroke_hex, sw, brush, el.id, dark);
            } else {
                let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
                let c = r.center();
                match feel {
                    StrokeFeel::Crisp => {
                        let _ = writeln!(
                            out,
                            r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}" fill="none" stroke="{stroke_hex}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"{dash_attr}/>"#,
                            fmt_num(c.x),
                            fmt_num(c.y),
                            fmt_num(r.w * 0.5),
                            fmt_num(r.h * 0.5),
                            fmt_num(sw),
                        );
                    }
                    StrokeFeel::Sketch => {
                        let passes = sketch_ellipse_passes(*origin, *size, el.id);
                        write_stroke_passes(
                            out,
                            &passes,
                            &stroke_hex,
                            sw,
                            &dash_attr,
                            el.style.stroke_style.dash_pattern().is_some(),
                        );
                    }
                }
            }
        }
        ElementKind::Diamond { origin, size } => {
            if brush != StrokeBrush::Default {
                let passes = element_stroke_passes(el, feel);
                write_brushed_stroke_passes(out, &passes, &stroke_hex, sw, brush, el.id, dark);
            } else {
                let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
                match feel {
                    StrokeFeel::Crisp => {
                        let pts = diamond_points_attr(r);
                        let _ = writeln!(
                            out,
                            r#"<polygon points="{pts}" fill="none" stroke="{stroke_hex}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"{dash_attr}/>"#,
                            fmt_num(sw),
                        );
                    }
                    StrokeFeel::Sketch => {
                        let passes = sketch_diamond_passes(*origin, *size, el.id);
                        write_stroke_passes(
                            out,
                            &passes,
                            &stroke_hex,
                            sw,
                            &dash_attr,
                            el.style.stroke_style.dash_pattern().is_some(),
                        );
                    }
                }
            }
        }
        ElementKind::Connector {
            start,
            end,
            start_head,
            end_head,
            ..
        } => {
            if brush != StrokeBrush::Default {
                let passes = element_stroke_passes(el, feel);
                write_brushed_stroke_passes(out, &passes, &stroke_hex, sw, brush, el.id, dark);
            } else {
                let (s, e) = connector_trimmed_endpoints(*start, *end, *start_head, *end_head, sw);
                match feel {
                    StrokeFeel::Crisp => {
                        let _ = writeln!(
                            out,
                            r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{stroke_hex}" stroke-width="{}" stroke-linecap="round"{dash_attr}/>"#,
                            fmt_num(s.x),
                            fmt_num(s.y),
                            fmt_num(e.x),
                            fmt_num(e.y),
                            fmt_num(sw),
                        );
                    }
                    StrokeFeel::Sketch => {
                        let passes = sketch_line_passes(s, e, el.id, 1.0, false, false);
                        write_stroke_passes(
                            out,
                            &passes,
                            &stroke_hex,
                            sw,
                            &dash_attr,
                            el.style.stroke_style.dash_pattern().is_some(),
                        );
                    }
                }
            }
            render_arrowhead(
                out,
                *start,
                *end,
                *start_head,
                ArrowStroke {
                    width: sw,
                    hex: &stroke_hex,
                    feel,
                    brush,
                    seed: el.id ^ 0x101,
                    dark,
                },
            );
            render_arrowhead(
                out,
                *end,
                *start,
                *end_head,
                ArrowStroke {
                    width: sw,
                    hex: &stroke_hex,
                    feel,
                    brush,
                    seed: el.id ^ 0x202,
                    dark,
                },
            );
        }
        ElementKind::Freehand { points } => match points.as_slice() {
            [] => {}
            [only] => {
                let _ = writeln!(
                    out,
                    r#"<circle cx="{}" cy="{}" r="{}" fill="{stroke_hex}"/>"#,
                    fmt_num(only.x),
                    fmt_num(only.y),
                    fmt_num(sw * 0.5),
                );
            }
            pts => {
                if brush != StrokeBrush::Default {
                    let passes = element_stroke_passes(el, feel);
                    write_brushed_stroke_passes(out, &passes, &stroke_hex, sw, brush, el.id, dark);
                } else {
                    let curves = smooth_freehand_curves(pts);
                    if !curves.is_empty() {
                        let mut d = String::new();
                        let first = curves[0].0;
                        let _ = write!(d, "M {} {}", fmt_num(first.x), fmt_num(first.y));
                        for (_, ctrl, p1) in curves {
                            let _ = write!(
                                d,
                                " Q {} {} {} {}",
                                fmt_num(ctrl.x),
                                fmt_num(ctrl.y),
                                fmt_num(p1.x),
                                fmt_num(p1.y),
                            );
                        }
                        let _ = writeln!(
                            out,
                            r#"<path d="{d}" fill="none" stroke="{stroke_hex}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"{dash_attr}/>"#,
                            fmt_num(sw),
                        );
                    }
                }
            }
        },
        ElementKind::Highlighter { points } => {
            let hsw = sw * HIGHLIGHTER_WIDTH_MULTIPLIER;
            let hop = fmt_num(HIGHLIGHTER_OPACITY);
            match points.as_slice() {
                [] => {}
                [only] => {
                    let half = hsw * 0.5;
                    let _ = writeln!(
                        out,
                        r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{stroke_hex}" fill-opacity="{hop}"/>"#,
                        fmt_num(only.x - half),
                        fmt_num(only.y - half),
                        fmt_num(hsw),
                        fmt_num(hsw),
                    );
                }
                pts => {
                    let curves = smooth_freehand_curves(pts);
                    if !curves.is_empty() {
                        let mut d = String::new();
                        let first = curves[0].0;
                        let _ = write!(d, "M {} {}", fmt_num(first.x), fmt_num(first.y));
                        for (_, ctrl, p1) in curves {
                            let _ = write!(
                                d,
                                " Q {} {} {} {}",
                                fmt_num(ctrl.x),
                                fmt_num(ctrl.y),
                                fmt_num(p1.x),
                                fmt_num(p1.y),
                            );
                        }
                        let _ = writeln!(
                            out,
                            r#"<path d="{d}" fill="none" stroke="{stroke_hex}" stroke-width="{}" stroke-opacity="{hop}" stroke-linecap="square" stroke-linejoin="bevel"/>"#,
                            fmt_num(hsw),
                        );
                    }
                }
            }
        }
        ElementKind::Image {
            origin,
            size,
            mime,
            data_base64,
        } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let _ = writeln!(
                out,
                r#"<image x="{}" y="{}" width="{}" height="{}" href="data:{mime};base64,{data_base64}" preserveAspectRatio="none"/>"#,
                fmt_num(r.x),
                fmt_num(r.y),
                fmt_num(r.w),
                fmt_num(r.h),
            );
        }
        ElementKind::NoteCard {
            origin,
            size,
            title,
            excerpt,
            ..
        } => {
            write_card_svg(
                out,
                CardSvg {
                    rect: RectF::new(origin.x, origin.y, size.x, size.y).normalized(),
                    clip_id: &format!("clip-{idx}-{}", el.id),
                    title,
                    body: excerpt,
                    is_note_card: true,
                    accent: &el.style.stroke,
                    dark,
                },
            );
        }
        ElementKind::TextCard {
            origin,
            size,
            title,
            body,
        } => {
            write_card_svg(
                out,
                CardSvg {
                    rect: RectF::new(origin.x, origin.y, size.x, size.y).normalized(),
                    clip_id: &format!("clip-{idx}-{}", el.id),
                    title,
                    body,
                    is_note_card: false,
                    accent: &el.style.stroke,
                    dark,
                },
            );
        }
        ElementKind::Text {
            origin,
            content,
            font_size,
            align,
        } => {
            let anchor = match align {
                TextAlign::Left => "start",
                TextAlign::Center => "middle",
                TextAlign::Right => "end",
            };
            let line_h = *font_size * 1.35;
            let first_y = origin.y + *font_size * 0.92;
            let _ = write!(
                out,
                r#"<text x="{}" y="{}" fill="{stroke_hex}" font-family="{}" font-size="{}" text-anchor="{anchor}" xml:space="preserve">"#,
                fmt_num(origin.x),
                fmt_num(first_y),
                escape_xml_attr(SVG_FONT_FAMILY),
                fmt_num(*font_size),
            );
            for (line_idx, line) in content.split('\n').enumerate() {
                let dy = if line_idx == 0 { 0.0 } else { line_h };
                let _ = write!(
                    out,
                    r#"<tspan x="{}" dy="{}">{}</tspan>"#,
                    fmt_num(origin.x),
                    fmt_num(dy),
                    escape_xml_text(line),
                );
            }
            out.push_str("</text>\n");
        }
    }

    // Render optional centered label inside fillable shapes (`Rect`, `Ellipse`, `Diamond`).
    if let Some(label) = el.shape_label() {
        let r = element_bounds(el).normalized();
        let center = r.center();
        let font_size = SHAPE_LABEL_FONT_SIZE;
        let line_h = font_size * 1.35;
        let lines: Vec<&str> = label.split('\n').collect();
        let total_h = lines.len() as f32 * line_h;
        let first_y = center.y - total_h * 0.5 + font_size * 0.92;
        let text_hex = if el.style.fill == FillStyle::Solid {
            el.style.stroke.solid_contrast_rgba(dark).to_hex()
        } else {
            CanvasColor::Ink.stroke_hex(dark)
        };
        let _ = write!(
            out,
            r#"<text x="{}" y="{}" fill="{text_hex}" font-family="{}" font-size="{}" text-anchor="middle" xml:space="preserve">"#,
            fmt_num(center.x),
            fmt_num(first_y),
            escape_xml_attr(SVG_FONT_FAMILY),
            fmt_num(font_size),
        );
        for (line_idx, line) in lines.iter().enumerate() {
            let dy = if line_idx == 0 { 0.0 } else { line_h };
            let _ = write!(
                out,
                r#"<tspan x="{}" dy="{}">{}</tspan>"#,
                fmt_num(center.x),
                fmt_num(dy),
                escape_xml_text(line),
            );
        }
        out.push_str("</text>\n");
    }

    if wrap_opacity {
        out.push_str("</g>\n");
    }
}

fn render_fill(
    out: &mut String,
    el: &CanvasElement,
    idx: usize,
    feel: StrokeFeel,
    dark: bool,
    stroke_hex: &str,
) {
    match el.style.fill {
        FillStyle::None => {}
        FillStyle::Tint => {
            let tint = el.style.stroke.tint_rgba(dark);
            write_filled_shape(out, el, feel, &tint.to_hex(), tint.a);
        }
        FillStyle::Card => {
            let card = CanvasColor::card_fill_rgba(dark);
            write_filled_shape(out, el, feel, &card.to_hex(), 1.0);
        }
        FillStyle::Solid => {
            write_filled_shape(out, el, feel, stroke_hex, 1.0);
        }
        FillStyle::Hatch
        | FillStyle::CrossHatch
        | FillStyle::Dots
        | FillStyle::Zigzag
        | FillStyle::Marker => {
            let geom = generate_fill_geometry(el, feel);
            if geom.strokes.is_empty() && geom.dots.is_empty() {
                return;
            }
            let _ = writeln!(out, r#"<g clip-path="url(#clip-{idx}-{})">"#, el.id);
            if !geom.strokes.is_empty() {
                write_polylines_path(
                    out,
                    &geom.strokes,
                    stroke_hex,
                    geom.stroke_width,
                    geom.alpha,
                    "",
                );
            }
            if !geom.dots.is_empty() {
                let _ = writeln!(
                    out,
                    r#"<g fill="{stroke_hex}" fill-opacity="{}">"#,
                    fmt_alpha(geom.alpha)
                );
                for (center, r) in geom.dots {
                    let _ = writeln!(
                        out,
                        r#"<circle cx="{}" cy="{}" r="{}"/>"#,
                        fmt_num(center.x),
                        fmt_num(center.y),
                        fmt_num(r),
                    );
                }
                out.push_str("</g>\n");
            }
            out.push_str("</g>\n");
        }
    }
}

struct CardSvg<'a> {
    rect: RectF,
    clip_id: &'a str,
    title: &'a str,
    body: &'a str,
    is_note_card: bool,
    accent: &'a CanvasColor,
    dark: bool,
}

fn write_card_svg(out: &mut String, card: CardSvg<'_>) {
    let r = card.rect;
    let rad = 10.0_f32.min(r.w * 0.5).min(r.h * 0.5);
    let card_bg = CanvasColor::card_fill_rgba(card.dark).to_hex();
    let tint = card.accent.tint_rgba(card.dark);
    let accent_hex = card.accent.stroke_hex(card.dark);
    let fg_hex = CanvasColor::Ink.stroke_hex(card.dark);
    let muted_hex = CanvasColor::Gray.stroke_hex(card.dark);
    let border_hex = if *card.accent == CanvasColor::Ink {
        if card.dark { "#33333b" } else { "#d4d8e0" }.to_owned()
    } else {
        accent_hex.clone()
    };
    let header_h = 34.0_f32;
    let has_header = card.is_note_card || !card.title.trim().is_empty();

    // 1. Opaque card background + optional subtle semantic tint
    let _ = writeln!(
        out,
        r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" ry="{}" fill="{card_bg}" stroke="none"/>"#,
        fmt_num(r.x),
        fmt_num(r.y),
        fmt_num(r.w),
        fmt_num(r.h),
        fmt_num(rad),
        fmt_num(rad),
    );
    if *card.accent != CanvasColor::Ink {
        let _ = writeln!(
            out,
            r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" ry="{}" fill="{}" fill-opacity="{}" stroke="none"/>"#,
            fmt_num(r.x),
            fmt_num(r.y),
            fmt_num(r.w),
            fmt_num(r.h),
            fmt_num(rad),
            fmt_num(rad),
            tint.to_hex(),
            fmt_alpha(tint.a * 0.65),
        );
    }

    // 2. Clipped interior: top accent bar, header title, divider, and multi-line body preview
    let _ = writeln!(out, r#"<g clip-path="url(#{})">"#, card.clip_id);
    if *card.accent != CanvasColor::Ink || card.is_note_card {
        let strip_hex = if *card.accent == CanvasColor::Ink {
            CanvasColor::Blue.stroke_hex(card.dark)
        } else {
            accent_hex
        };
        let _ = writeln!(
            out,
            r#"<rect x="{}" y="{}" width="{}" height="3" fill="{strip_hex}" fill-opacity="0.75"/>"#,
            fmt_num(r.x),
            fmt_num(r.y),
            fmt_num(r.w),
        );
    }

    let pad_x = 12.0_f32;
    let body_top = if has_header {
        let title_text = if card.title.trim().is_empty() {
            "Note"
        } else {
            card.title.trim()
        };
        let _ = writeln!(
            out,
            r#"<text x="{}" y="{}" fill="{fg_hex}" font-family="{}" font-size="13.5" font-weight="600" xml:space="preserve">{}</text>"#,
            fmt_num(r.x + pad_x),
            fmt_num(r.y + 23.0),
            escape_xml_attr(SVG_FONT_FAMILY),
            escape_xml_text(title_text),
        );
        let div_y = r.y + header_h;
        let _ = writeln!(
            out,
            r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{muted_hex}" stroke-opacity="0.22" stroke-width="1"/>"#,
            fmt_num(r.x),
            fmt_num(div_y),
            fmt_num(r.x + r.w),
            fmt_num(div_y),
        );
        div_y + 18.0
    } else {
        r.y + 24.0
    };

    if !card.body.trim().is_empty() {
        let body_fs = 12.0_f32;
        let line_h = 17.5_f32;
        let max_lines = (((r.bottom() - body_top) / line_h).floor() as usize).clamp(1, 24);
        let _ = write!(
            out,
            r#"<text x="{}" y="{}" fill="{}" font-family="{}" font-size="{}" xml:space="preserve">"#,
            fmt_num(r.x + pad_x),
            fmt_num(body_top),
            if card.is_note_card {
                &muted_hex
            } else {
                &fg_hex
            },
            escape_xml_attr(SVG_FONT_FAMILY),
            fmt_num(body_fs),
        );
        for (line_idx, line) in card.body.split('\n').take(max_lines).enumerate() {
            let dy = if line_idx == 0 { 0.0 } else { line_h };
            let _ = write!(
                out,
                r#"<tspan x="{}" dy="{}">{}</tspan>"#,
                fmt_num(r.x + pad_x),
                fmt_num(dy),
                escape_xml_text(line),
            );
        }
        out.push_str("</text>\n");
    }
    out.push_str("</g>\n");

    // 3. Crisp 1.3 px rounded card border
    let _ = writeln!(
        out,
        r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" ry="{}" fill="none" stroke="{border_hex}" stroke-width="1.3"/>"#,
        fmt_num(r.x),
        fmt_num(r.y),
        fmt_num(r.w),
        fmt_num(r.h),
        fmt_num(rad),
        fmt_num(rad),
    );
}

fn write_filled_shape(
    out: &mut String,
    el: &CanvasElement,
    feel: StrokeFeel,
    fill_hex: &str,
    fill_opacity: f32,
) {
    let op_attr = if fill_opacity < 0.999 {
        format!(r#" fill-opacity="{}""#, fmt_alpha(fill_opacity))
    } else {
        String::new()
    };
    if let Some(poly) = element_fill_polygon(el, feel) {
        let pts = points_attr(&poly);
        let _ = writeln!(
            out,
            r#"<polygon points="{pts}" fill="{fill_hex}"{op_attr} stroke="none"/>"#,
        );
        return;
    }
    match &el.kind {
        ElementKind::Rect {
            origin,
            size,
            radius,
        } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let rad = radius.px().min(r.w * 0.5).min(r.h * 0.5).max(0.0);
            if rad > 0.0 {
                let _ = writeln!(
                    out,
                    r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" ry="{}" fill="{fill_hex}"{op_attr} stroke="none"/>"#,
                    fmt_num(r.x),
                    fmt_num(r.y),
                    fmt_num(r.w),
                    fmt_num(r.h),
                    fmt_num(rad),
                    fmt_num(rad),
                );
            } else {
                let _ = writeln!(
                    out,
                    r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{fill_hex}"{op_attr} stroke="none"/>"#,
                    fmt_num(r.x),
                    fmt_num(r.y),
                    fmt_num(r.w),
                    fmt_num(r.h),
                );
            }
        }
        ElementKind::Ellipse { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let c = r.center();
            let _ = writeln!(
                out,
                r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}" fill="{fill_hex}"{op_attr} stroke="none"/>"#,
                fmt_num(c.x),
                fmt_num(c.y),
                fmt_num(r.w * 0.5),
                fmt_num(r.h * 0.5),
            );
        }
        ElementKind::Diamond { origin, size } => {
            let r = RectF::new(origin.x, origin.y, size.x, size.y).normalized();
            let pts = diamond_points_attr(r);
            let _ = writeln!(
                out,
                r#"<polygon points="{pts}" fill="{fill_hex}"{op_attr} stroke="none"/>"#,
            );
        }
        _ => {}
    }
}

fn render_arrowhead(
    out: &mut String,
    tip: Vec2,
    from: Vec2,
    head: ArrowHead,
    stroke: ArrowStroke<'_>,
) {
    let Some(geom) = arrowhead_geometry(tip, from, head, stroke.width) else {
        return;
    };
    if geom.filled {
        let pts_vec = if stroke.feel == StrokeFeel::Sketch {
            sketch_filled_arrowhead_polygon(tip, from, head, stroke.width, stroke.seed)
                .unwrap_or(geom.points)
        } else {
            geom.points
        };
        let pts = points_attr(&pts_vec);
        let _ = writeln!(
            out,
            r#"<polygon points="{pts}" fill="{}" stroke="{}" stroke-width="{}" stroke-linejoin="round"/>"#,
            stroke.hex,
            stroke.hex,
            fmt_num((stroke.width * 0.5).max(1.0)),
        );
    } else if stroke.brush != StrokeBrush::Default {
        let passes = if stroke.feel == StrokeFeel::Sketch {
            sketch_open_arrowhead_passes(tip, from, stroke.width, stroke.seed)
        } else {
            vec![
                StrokePass::primary(vec![geom.points[0], geom.points[1]]),
                StrokePass::primary(vec![geom.points[1], geom.points[2]]),
            ]
        };
        write_brushed_stroke_passes(
            out,
            &passes,
            stroke.hex,
            stroke.width,
            stroke.brush,
            stroke.seed,
            stroke.dark,
        );
    } else if stroke.feel == StrokeFeel::Sketch {
        let passes = sketch_open_arrowhead_passes(tip, from, stroke.width, stroke.seed);
        write_stroke_passes(out, &passes, stroke.hex, stroke.width, "", false);
    } else {
        let pts = points_attr(&geom.points);
        let _ = writeln!(
            out,
            r#"<polyline points="{pts}" fill="none" stroke="{}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/>"#,
            stroke.hex,
            fmt_num(stroke.width),
        );
    }
}

fn write_brushed_stroke_passes(
    out: &mut String,
    passes: &[StrokePass],
    stroke_hex: &str,
    base_width: f32,
    brush: StrokeBrush,
    seed: u64,
    _dark: bool,
) {
    for (idx, pass) in passes.iter().enumerate() {
        // Crayon and oil pastel already carry rich textured volume; keep only primary passes so
        // shapes stay crisp rather than muddy.
        if matches!(brush, StrokeBrush::Crayon | StrokeBrush::OilPastel) && !pass.is_primary() {
            continue;
        }
        let geom = build_brush_geometry(
            &pass.points,
            (base_width * pass.width_scale).max(0.5),
            brush,
            seed.wrapping_add((idx as u64).wrapping_mul(997)),
        );
        for (poly, op) in geom.polygons {
            if poly.len() < 3 {
                continue;
            }
            let alpha = (pass.opacity_scale * op).clamp(0.0, 1.0);
            let op_attr = if alpha < 0.999 {
                format!(r#" fill-opacity="{}""#, fmt_alpha(alpha))
            } else {
                String::new()
            };
            let pts = points_attr(&poly);
            let _ = writeln!(
                out,
                r#"<polygon points="{pts}" fill="{stroke_hex}"{op_attr} stroke="none"/>"#,
            );
        }
        for (line, ws, op) in geom.polylines {
            let sw = (base_width * pass.width_scale * ws).max(0.4);
            let alpha = (pass.opacity_scale * op).clamp(0.0, 1.0);
            write_polylines_path(out, &[line], stroke_hex, sw, alpha, "");
        }
        if !geom.dots.is_empty() {
            // Bucket dots into 3 opacity tiers (light dust / mid grain / dark ridge) so SVG export
            // preserves crayon granule depth without repeating fill-opacity on every circle.
            let mut buckets: [Vec<(Vec2, f32)>; 3] = Default::default();
            for (center, r, op) in geom.dots {
                let tier = if op < 0.50 {
                    0
                } else if op < 0.72 {
                    1
                } else {
                    2
                };
                buckets[tier].push((center, r));
            }
            let tier_alphas = [0.44_f32, 0.64_f32, 0.96_f32];
            for (tier, dots) in buckets.into_iter().enumerate() {
                if dots.is_empty() {
                    continue;
                }
                let alpha = (pass.opacity_scale * tier_alphas[tier]).clamp(0.0, 1.0);
                let _ = writeln!(
                    out,
                    r#"<g fill="{stroke_hex}" fill-opacity="{}">"#,
                    fmt_alpha(alpha)
                );
                for (center, r) in dots {
                    let size = r * 2.0;
                    let rx = r * 0.35;
                    let _ = writeln!(
                        out,
                        r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}"/>"#,
                        fmt_num(center.x - r),
                        fmt_num(center.y - r),
                        fmt_num(size),
                        fmt_num(size),
                        fmt_num(rx),
                    );
                }
                out.push_str("</g>\n");
            }
        }
    }
}

fn write_stroke_passes(
    out: &mut String,
    passes: &[StrokePass],
    stroke_hex: &str,
    base_width: f32,
    dash_attr: &str,
    dashed: bool,
) {
    let mut primary = Vec::new();
    let mut secondary = Vec::new();
    let mut sec_w_scale = 0.78_f32;
    let mut sec_op_scale = 0.72_f32;
    for pass in passes {
        if pass.is_primary() {
            primary.push(pass.points.clone());
        } else if !dashed {
            sec_w_scale = pass.width_scale;
            sec_op_scale = pass.opacity_scale;
            secondary.push(pass.points.clone());
        }
    }
    if !primary.is_empty() {
        write_polylines_path(out, &primary, stroke_hex, base_width, 1.0, dash_attr);
    }
    if !secondary.is_empty() {
        write_polylines_path(
            out,
            &secondary,
            stroke_hex,
            (base_width * sec_w_scale).max(0.6),
            sec_op_scale,
            "",
        );
    }
}

#[derive(Clone, Copy)]
struct ArrowStroke<'a> {
    width: f32,
    hex: &'a str,
    feel: StrokeFeel,
    brush: StrokeBrush,
    seed: u64,
    dark: bool,
}

fn write_polylines_path(
    out: &mut String,
    polylines: &[Vec<Vec2>],
    stroke_hex: &str,
    stroke_width: f32,
    stroke_opacity: f32,
    dash_attr: &str,
) {
    let mut d = String::new();
    for poly in polylines {
        if poly.len() < 2 {
            continue;
        }
        if !d.is_empty() {
            d.push(' ');
        }
        let _ = write!(d, "M {} {}", fmt_num(poly[0].x), fmt_num(poly[0].y));
        for p in &poly[1..] {
            let _ = write!(d, " L {} {}", fmt_num(p.x), fmt_num(p.y));
        }
    }
    if d.is_empty() {
        return;
    }
    let op_attr = if stroke_opacity < 0.999 {
        format!(r#" stroke-opacity="{}""#, fmt_alpha(stroke_opacity))
    } else {
        String::new()
    };
    let _ = writeln!(
        out,
        r#"<path d="{d}" fill="none" stroke="{stroke_hex}" stroke-width="{}"{op_attr} stroke-linecap="round" stroke-linejoin="round"{dash_attr}/>"#,
        fmt_num(stroke_width),
    );
}

fn diamond_points_attr(r: RectF) -> String {
    let cx = r.x + r.w * 0.5;
    let cy = r.y + r.h * 0.5;
    points_attr(&[
        Vec2::new(cx, r.y),
        Vec2::new(r.x + r.w, cy),
        Vec2::new(cx, r.y + r.h),
        Vec2::new(r.x, cy),
    ])
}

fn points_attr(pts: &[Vec2]) -> String {
    let mut s = String::new();
    for (i, p) in pts.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        let _ = write!(s, "{},{}", fmt_num(p.x), fmt_num(p.y));
    }
    s
}

fn fmt_num(v: f32) -> String {
    let rounded = (v * 100.0).round() / 100.0;
    let clean = if rounded.abs() < 0.005 { 0.0 } else { rounded };
    let s = format!("{clean:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn fmt_alpha(v: f32) -> String {
    let clean = v.clamp(0.0, 1.0);
    let s = format!("{clean:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn escape_xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

fn escape_xml_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Rejects dangerous SVG elements (`<script>`, `<foreignObject>`, `<feImage>`), and rejects
/// `<image>` unless it carries exclusively an inline `data:image/(png|jpeg|webp);base64,` URI.
fn find_unsafe_tag(svg: &str) -> Option<&'static str> {
    const ALWAYS_FORBIDDEN: [&str; 3] = ["script", "foreignobject", "feimage"];
    let bytes = svg.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let is_closing = j < bytes.len() && bytes[j] == b'/';
            if is_closing {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
            }
            let start = j;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric()
                    || bytes[j] == b'-'
                    || bytes[j] == b'_'
                    || bytes[j] == b':')
            {
                j += 1;
            }
            let name = &svg[start..j];
            for forbidden in ALWAYS_FORBIDDEN {
                if name.eq_ignore_ascii_case(forbidden) {
                    return Some(forbidden);
                }
            }
            if !is_closing && name.eq_ignore_ascii_case("image") {
                let tag_end = svg[j..].find('>').map(|rel| j + rel);
                let Some(end_idx) = tag_end else {
                    return Some("image");
                };
                if !is_safe_inline_image_tag(&svg[j..end_idx]) {
                    return Some("image");
                }
                i = end_idx + 1;
                continue;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    None
}

fn is_safe_inline_image_tag(attrs: &str) -> bool {
    let mut found_href = false;
    let mut rest = attrs;
    while let Some(eq) = rest.find('=') {
        let name = rest[..eq]
            .split_ascii_whitespace()
            .next_back()
            .unwrap_or("");
        let after_eq = rest[eq + 1..].trim_start();
        let Some(quote) = after_eq.as_bytes().first().copied() else {
            return false;
        };
        if quote != b'"' && quote != b'\'' {
            return false;
        }
        let val_start = 1;
        let Some(val_end) = after_eq[val_start..].find(quote as char) else {
            return false;
        };
        let value = &after_eq[val_start..val_start + val_end];
        if name.eq_ignore_ascii_case("href") || name.eq_ignore_ascii_case("xlink:href") {
            let safe_prefix = value.starts_with("data:image/png;base64,")
                || value.starts_with("data:image/jpeg;base64,")
                || value.starts_with("data:image/webp;base64,");
            if !safe_prefix {
                return false;
            }
            found_href = true;
        }
        rest = &after_eq[val_start + val_end + 1..];
    }
    found_href
}

/// Encodes raw bytes to standard RFC 4648 base64 (without line breaks).
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Decodes standard RFC 4648 base64 (ignoring ASCII whitespace), returning `None` on invalid input.
pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.is_empty() || !clean.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    for chunk in clean.as_chunks::<4>().0 {
        let v0 = u32::from(val(chunk[0])?);
        let v1 = u32::from(val(chunk[1])?);
        if chunk[2] == b'=' {
            if chunk[3] != b'=' {
                return None;
            }
            let n = (v0 << 18) | (v1 << 12);
            out.push(((n >> 16) & 0xff) as u8);
        } else if chunk[3] == b'=' {
            let v2 = u32::from(val(chunk[2])?);
            let n = (v0 << 18) | (v1 << 12) | (v2 << 6);
            out.push(((n >> 16) & 0xff) as u8);
            out.push(((n >> 8) & 0xff) as u8);
        } else {
            let v2 = u32::from(val(chunk[2])?);
            let v3 = u32::from(val(chunk[3])?);
            let n = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
            out.push(((n >> 16) & 0xff) as u8);
            out.push(((n >> 8) & 0xff) as u8);
            out.push((n & 0xff) as u8);
        }
    }
    Some(out)
}

fn contains_svg_root(svg: &str) -> bool {
    let lower = svg.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(pos) = rest.find("<svg") {
        let after = &rest[pos + 4..];
        if after
            .as_bytes()
            .first()
            .is_none_or(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/')
        {
            return true;
        }
        rest = after;
    }
    false
}

/// Extracts the JSON string stored inside `<metadata id="diana-canvas-v1">...</metadata>`.
fn extract_metadata_payload(svg: &str) -> Option<String> {
    let lower = svg.to_ascii_lowercase();
    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find("<metadata") {
        let tag_start = search_from + rel;
        let after_name = tag_start + "<metadata".len();
        if !svg
            .as_bytes()
            .get(after_name)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>')
        {
            search_from = after_name;
            continue;
        }
        let open_end = svg[after_name..].find('>')? + after_name;
        let attrs = &svg[after_name..open_end];
        if has_metadata_id(attrs) {
            let body_start = open_end + 1;
            let close_rel = lower[body_start..].find("</metadata>")?;
            let body = svg[body_start..body_start + close_rel].trim();
            return Some(decode_metadata_body(body));
        }
        search_from = open_end + 1;
    }
    None
}

fn has_metadata_id(attrs: &str) -> bool {
    let lower = attrs.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(pos) = rest.find("id") {
        let before_ok = pos == 0 || rest.as_bytes()[pos - 1].is_ascii_whitespace();
        let after = &rest[pos + 2..];
        if before_ok {
            let trimmed = after.trim_start();
            if let Some(eq_rest) = trimmed.strip_prefix('=') {
                let val = eq_rest.trim_start();
                if let Some(q) = val.chars().next().filter(|&c| c == '"' || c == '\'') {
                    let inner = &val[1..];
                    if let Some(end) = inner.find(q)
                        && &inner[..end] == METADATA_ID
                    {
                        return true;
                    }
                }
            }
        }
        rest = after;
    }
    false
}

fn decode_metadata_body(body: &str) -> String {
    if !body.contains("<![CDATA[") {
        return unescape_xml(body);
    }
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find("<![CDATA[") {
        let inner = &rest[start + "<![CDATA[".len()..];
        if let Some(end) = inner.find("]]>") {
            out.push_str(&inner[..end]);
            rest = &inner[end + "]]>".len()..];
        } else {
            out.push_str(inner);
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{CanvasBackground, CornerRadius, ElementStyle, StrokeStyle, StrokeWidth};

    fn full_featured_doc(feel: StrokeFeel) -> CanvasDoc {
        let mut doc = CanvasDoc::new(feel);
        doc.background = CanvasBackground::Theme;

        // 1. All 9 FillStyles across Rect (all 4 CornerRadius), Ellipse, Diamond
        for (i, &fill) in FillStyle::ALL.iter().enumerate() {
            let color = CanvasColor::PALETTE[i % CanvasColor::PALETTE.len()].clone();
            let radius = CornerRadius::ALL[i % CornerRadius::ALL.len()];
            let sw = StrokeWidth::ALL[i % StrokeWidth::ALL.len()];
            let stroke_style = if i % 2 == 0 {
                StrokeStyle::Solid
            } else {
                StrokeStyle::Dashed
            };
            let style = ElementStyle {
                stroke: color,
                fill,
                stroke_width: sw,
                stroke_style,
                opacity: if i == 0 { 0.85 } else { 1.0 },
            };
            let x = (i as f32) * 110.0;
            let kind = match i % 3 {
                0 => ElementKind::Rect {
                    origin: Vec2::new(x, 0.0),
                    size: Vec2::new(90.0, 60.0),
                    radius,
                },
                1 => ElementKind::Ellipse {
                    origin: Vec2::new(x, 0.0),
                    size: Vec2::new(90.0, 60.0),
                },
                _ => ElementKind::Diamond {
                    origin: Vec2::new(x, 0.0),
                    size: Vec2::new(90.0, 60.0),
                },
            };
            doc.push(kind, style);
        }

        // 2. All 4 ArrowHeads
        for (i, &head) in ArrowHead::ALL.iter().enumerate() {
            let y = 100.0 + (i as f32) * 30.0;
            doc.push(
                ElementKind::Connector {
                    start: Vec2::new(10.0, y),
                    end: Vec2::new(160.0, y + 10.0),
                    start_head: if i == 3 {
                        ArrowHead::OpenV
                    } else {
                        ArrowHead::None
                    },
                    end_head: head,
                    start_binding: (i == 0).then_some(crate::canvas::ConnectorBinding {
                        element_id: 1,
                        anchor: crate::canvas::ShapeAnchor::Point { index: 1 },
                    }),
                    end_binding: (i == 0).then_some(crate::canvas::ConnectorBinding {
                        element_id: 2,
                        anchor: crate::canvas::ShapeAnchor::Edge { edge: 3, t: 0.4 },
                    }),
                },
                ElementStyle {
                    stroke: CanvasColor::Blue,
                    stroke_style: if i % 2 == 1 {
                        StrokeStyle::Dashed
                    } else {
                        StrokeStyle::Solid
                    },
                    ..ElementStyle::default()
                },
            );
        }

        // 3. Freehand stroke
        doc.push(
            ElementKind::Freehand {
                points: vec![
                    Vec2::new(200.0, 100.0),
                    Vec2::new(220.0, 120.0),
                    Vec2::new(250.0, 110.0),
                    Vec2::new(280.0, 140.0),
                ],
            },
            ElementStyle {
                stroke: CanvasColor::Custom("#ff6600".into()),
                stroke_width: StrokeWidth::Bold,
                ..ElementStyle::default()
            },
        );

        // 4. Text with XML special chars, quotes, CJK, multi-line, and CDATA terminator `]]>`
        doc.push(
            ElementKind::Text {
                origin: Vec2::new(320.0, 110.0),
                content: "Line 1: <tag> & \"quotes\" 'single' ]]> <script>alert(1)</script>\n第二行：中文测试"
                    .into(),
                font_size: 18.0,
                align: TextAlign::Center,
            },
            ElementStyle {
                stroke: CanvasColor::Ink,
                ..ElementStyle::default()
            },
        );

        doc
    }

    #[test]
    fn round_trip_preserves_every_element_fill_arrow_radius_feel_and_special_text() {
        for feel in [StrokeFeel::Crisp, StrokeFeel::Sketch] {
            for dark in [false, true] {
                let doc = full_featured_doc(feel);
                let svg = to_svg(&doc, dark).expect("serialize svg");
                assert!(is_canvas_svg(&svg));
                assert!(svg.contains("<svg "));
                assert!(svg.contains(METADATA_ID));
                assert!(svg.contains("PingFang SC"));
                // Never leaks raw unsafe tags even when user text contains `<script>`
                assert!(find_unsafe_tag(&svg).is_none());

                let parsed = from_svg(&svg).expect("parse svg back");
                assert_eq!(parsed, doc);
            }
        }
    }

    #[test]
    fn empty_canvas_exports_valid_default_viewbox_and_round_trips() {
        let doc = CanvasDoc::default();
        let svg = to_svg(&doc, false).unwrap();
        assert!(svg.contains(r#"viewBox="0 0 320 200""#));
        assert!(is_canvas_svg(&svg));
        assert_eq!(from_svg(&svg).unwrap(), doc);
    }

    #[test]
    fn rejects_plain_corrupted_oversized_and_unsafe_svgs() {
        // Plain SVG without metadata
        let plain =
            r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10"/></svg>"#;
        assert!(!is_canvas_svg(plain));
        assert!(matches!(from_svg(plain), Err(CanvasError::MissingMetadata)));

        // Non-SVG text
        assert!(matches!(
            from_svg("not an svg"),
            Err(CanvasError::InvalidSvg(_))
        ));

        // Corrupted JSON inside metadata
        let bad_json = r#"<svg xmlns="http://www.w3.org/2000/svg"><metadata id="diana-canvas-v1"><![CDATA[{bad]]></metadata></svg>"#;
        assert!(matches!(
            from_svg(bad_json),
            Err(CanvasError::InvalidJson(_))
        ));

        // Unsupported version
        let bad_ver = r#"<svg xmlns="http://www.w3.org/2000/svg"><metadata id="diana-canvas-v1"><![CDATA[{"version":99,"elements":[]}]]></metadata></svg>"#;
        assert!(matches!(
            from_svg(bad_ver),
            Err(CanvasError::UnsupportedVersion(99))
        ));

        // Unsafe tags (case-insensitive)
        for unsafe_svg in [
            r#"<svg><script>alert(1)</script><metadata id="diana-canvas-v1">{}</metadata></svg>"#,
            r#"<svg><SCRIPT src="x.js"/><metadata id="diana-canvas-v1">{}</metadata></svg>"#,
            r#"<svg><foreignObject><div>x</div></foreignObject><metadata id="diana-canvas-v1">{}</metadata></svg>"#,
            r#"<svg><image href="http://evil/x.png"/><metadata id="diana-canvas-v1">{}</metadata></svg>"#,
            r#"<svg><filter><feImage href="x"/></filter><metadata id="diana-canvas-v1">{}</metadata></svg>"#,
        ] {
            assert!(!is_canvas_svg(unsafe_svg));
            assert!(
                matches!(from_svg(unsafe_svg), Err(CanvasError::UnsafeSvg(_))),
                "expected UnsafeSvg for: {unsafe_svg}"
            );
        }

        // Oversized SVG
        let huge = format!("<svg>{}</svg>", " ".repeat(MAX_SVG_BYTES + 16));
        assert!(!is_canvas_svg(&huge));
        assert!(matches!(from_svg(&huge), Err(CanvasError::TooLarge { .. })));
    }

    #[test]
    fn supports_split_cdata_and_single_quoted_metadata_id() {
        let doc = CanvasDoc::new(StrokeFeel::Crisp);
        let json = serde_json::to_string(&doc).unwrap();
        let (left, right) = json.split_at(json.len() / 2);
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg'><metadata id='{METADATA_ID}'><![CDATA[{left}]]><![CDATA[{right}]]></metadata></svg>"
        );
        assert!(is_canvas_svg(&svg));
        assert_eq!(from_svg(&svg).unwrap(), doc);
    }

    #[test]
    fn phase2_shape_labels_highlighter_groups_and_inline_image_round_trip() {
        let png_stub = b"\x89PNG\r\n\x1a\nfake-png-bytes";
        let b64 = encode_base64(png_stub);
        assert_eq!(decode_base64(&b64).as_deref(), Some(png_stub.as_slice()));

        let mut doc = CanvasDoc::new(StrokeFeel::Crisp);
        let r_id = doc.push(
            ElementKind::Rect {
                origin: Vec2::new(20.0, 20.0),
                size: Vec2::new(140.0, 60.0),
                radius: CornerRadius::Medium,
            },
            ElementStyle {
                stroke: CanvasColor::Blue,
                fill: FillStyle::Solid,
                ..ElementStyle::default()
            },
        );
        doc.get_mut(r_id).unwrap().label = Some("节点 A\n第二行".into());
        doc.get_mut(r_id).unwrap().group_id = Some(1);

        let h_id = doc.push(
            ElementKind::Highlighter {
                points: vec![Vec2::new(10.0, 100.0), Vec2::new(180.0, 105.0)],
            },
            ElementStyle {
                stroke: CanvasColor::Amber,
                ..ElementStyle::default()
            },
        );
        doc.get_mut(h_id).unwrap().group_id = Some(1);

        doc.push(
            ElementKind::Image {
                origin: Vec2::new(200.0, 20.0),
                size: Vec2::new(160.0, 100.0),
                mime: "image/png".into(),
                data_base64: b64.clone(),
            },
            ElementStyle::default(),
        );

        let svg = to_svg(&doc, false).expect("serialize phase 2 doc");
        assert!(svg.contains("节点 A"));
        assert!(svg.contains(r#"stroke-linecap="square""#));
        assert!(svg.contains("data:image/png;base64,"));
        assert!(is_canvas_svg(&svg));
        let restored = from_svg(&svg).expect("round-trip phase 2 doc");
        assert_eq!(restored, doc);

        // External/file/svg <image> tags must still be rejected as unsafe.
        for bad in [
            r#"<svg><image href="file:///etc/passwd"/><metadata id="diana-canvas-v1">{}</metadata></svg>"#,
            r#"<svg><image href="data:image/svg+xml;base64,PHN2Zz4="/><metadata id="diana-canvas-v1">{}</metadata></svg>"#,
        ] {
            assert!(!is_canvas_svg(bad));
            assert!(matches!(from_svg(bad), Err(CanvasError::UnsafeSvg(_))));
        }
    }

    #[test]
    fn phase3_note_card_text_card_preview_and_link_rewrite_round_trip() {
        use super::super::{
            extract_note_preview, rewrite_board_note_links, shape_snap_points,
            snap_connector_to_shapes, translate_element, update_bound_connectors,
        };
        let mut doc = CanvasDoc::new(StrokeFeel::Crisp);
        let note_id = doc.push(
            ElementKind::NoteCard {
                origin: Vec2::new(40.0, 40.0),
                size: Vec2::new(260.0, 180.0),
                note_path: "Projects/Diana.md".into(),
                title: "Diana".into(),
                excerpt: extract_note_preview(
                    "---\ntags: [rust]\n---\n# Heading\n- [x] Done task\nSee [Guide](guide.md) and **bold**.",
                    4,
                ),
            },
            ElementStyle {
                stroke: CanvasColor::Blue,
                ..ElementStyle::default()
            },
        );
        let text_id = doc.push(
            ElementKind::TextCard {
                origin: Vec2::new(360.0, 40.0),
                size: Vec2::new(240.0, 150.0),
                title: "Ideas".into(),
                body: "First line\nSecond line".into(),
            },
            ElementStyle {
                stroke: CanvasColor::Amber,
                ..ElementStyle::default()
            },
        );

        // Snap a connector between the two cards and verify dynamic follow.
        let right_mid = shape_snap_points(doc.get(note_id).unwrap())[5];
        let left_mid = shape_snap_points(doc.get(text_id).unwrap())[7];
        let snap_a = snap_connector_to_shapes(&doc, right_mid, None, 10.0, 8.0).unwrap();
        let snap_b = snap_connector_to_shapes(&doc, left_mid, None, 10.0, 8.0).unwrap();
        assert_eq!(snap_a.binding.element_id, note_id);
        assert_eq!(snap_b.binding.element_id, text_id);

        let conn_id = doc.push(
            ElementKind::Connector {
                start: snap_a.point,
                end: snap_b.point,
                start_head: ArrowHead::None,
                end_head: ArrowHead::OpenV,
                start_binding: Some(snap_a.binding),
                end_binding: Some(snap_b.binding),
            },
            ElementStyle::default(),
        );
        translate_element(doc.get_mut(note_id).unwrap(), 20.0, 40.0);
        update_bound_connectors(&mut doc, &[note_id]);
        if let ElementKind::Connector { start, .. } = &doc.get(conn_id).unwrap().kind {
            assert!((start.x - (right_mid.x + 20.0)).abs() < 0.01);
            assert!((start.y - (right_mid.y + 40.0)).abs() < 0.01);
        }

        // Verify SVG round-trip & preview extraction.
        let svg = to_svg(&doc, false).expect("serialize phase 3 board");
        assert!(svg.contains("Diana"));
        assert!(svg.contains("☑ Done task"));
        assert!(svg.contains("Ideas"));
        let restored = from_svg(&svg).expect("round-trip phase 3 board");
        assert_eq!(restored, doc);

        // Verify note link rewriting on note rename and board move.
        let root = std::path::PathBuf::from("vault");
        let old_note = root.join("Projects").join("Diana.md");
        let new_note = root.join("Work").join("Diana App.md");
        let rewritten = rewrite_board_note_links(
            &mut doc,
            &root,
            &root,
            &root.join("Boards"),
            &[(old_note, new_note)],
        );
        assert_eq!(rewritten, 1);
        match &doc.get(note_id).unwrap().kind {
            ElementKind::NoteCard {
                note_path, title, ..
            } => {
                assert_eq!(note_path, "../Work/Diana App.md");
                assert_eq!(title, "Diana App");
            }
            other => panic!("expected NoteCard, got {other:?}"),
        }
    }

    #[test]
    fn to_svg_with_feel_overrides_visible_paths_without_mutating_doc() {
        let mut doc = CanvasDoc::new(StrokeFeel::Crisp);
        doc.push(
            ElementKind::Rect {
                origin: Vec2::new(10.0, 10.0),
                size: Vec2::new(120.0, 70.0),
                radius: CornerRadius::Medium,
            },
            ElementStyle {
                fill: FillStyle::Tint,
                ..ElementStyle::default()
            },
        );
        let crisp_svg = to_svg_with_feel(&doc, StrokeFeel::Crisp, false).expect("crisp svg");
        let sketch_svg = to_svg_with_feel(&doc, StrokeFeel::Sketch, false).expect("sketch svg");
        assert!(crisp_svg.contains("<rect "));
        assert!(sketch_svg.contains("<path "));
        assert!(sketch_svg.contains("<polygon "));
        assert!(sketch_svg.contains("stroke-opacity="));
        // Metadata still preserves the original document cleanly.
        assert_eq!(from_svg(&sketch_svg).unwrap(), doc);

        // Crayon, oil pastel, and marker brush overrides emit pure-vector primitives.
        let crayon_svg = to_svg_with_style(&doc, StrokeFeel::Sketch, StrokeBrush::Crayon, false)
            .expect("crayon svg");
        assert!(crayon_svg.contains("<rect "));
        assert_eq!(from_svg(&crayon_svg).unwrap(), doc);

        let pastel_svg = to_svg_with_style(&doc, StrokeFeel::Sketch, StrokeBrush::OilPastel, false)
            .expect("oil pastel svg");
        assert!(pastel_svg.contains("<polygon "));
        assert_eq!(from_svg(&pastel_svg).unwrap(), doc);

        let marker_svg = to_svg_with_style(&doc, StrokeFeel::Crisp, StrokeBrush::Marker, false)
            .expect("marker svg");
        assert!(marker_svg.contains("<polygon "));
        assert_eq!(from_svg(&marker_svg).unwrap(), doc);
    }
}
