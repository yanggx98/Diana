//! Single-file standalone SVG 1.1 encoder and safe round-trip parser for [`CanvasDoc`].
//!
//! Every exported SVG embeds the lossless [`CanvasDoc`] JSON inside
//! `<metadata id="diana-canvas-v1"><![CDATA[...]]></metadata>` alongside pure standard SVG vector
//! primitives so any external Markdown viewer renders it identically while Diana can reopen it for
//! lossless editing.

use std::fmt::Write as _;

use super::{
    ArrowHead, CanvasColor, CanvasDoc, CanvasElement, CanvasError, ElementKind, FillStyle,
    MAX_SVG_BYTES, StrokeFeel, TextAlign,
    geometry::{
        RectF, Vec2, arrowhead_geometry, connector_trimmed_endpoints, doc_bounds,
        generate_fill_geometry, sketch_diamond, sketch_ellipse, sketch_line, sketch_open_arrowhead,
        sketch_rect, smooth_freehand_curves,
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

    // Emit <defs> clip paths for elements using patterned/textured fills.
    let mut has_defs = false;
    for (idx, el) in doc.elements.iter().enumerate() {
        if el.kind.is_fillable() && is_textured_fill(el.style.fill) {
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
        render_element(&mut out, el, idx, doc.stroke_feel, dark);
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
        _ => {}
    }
}

fn render_element(out: &mut String, el: &CanvasElement, idx: usize, feel: StrokeFeel, dark: bool) {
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
                    let paths = sketch_rect(*origin, *size, *radius, el.id);
                    write_polylines_path(out, &paths, &stroke_hex, sw, 1.0, &dash_attr);
                }
            }
        }
        ElementKind::Ellipse { origin, size } => {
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
                    let paths = sketch_ellipse(*origin, *size, el.id);
                    write_polylines_path(out, &paths, &stroke_hex, sw, 1.0, &dash_attr);
                }
            }
        }
        ElementKind::Diamond { origin, size } => {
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
                    let paths = sketch_diamond(*origin, *size, el.id);
                    write_polylines_path(out, &paths, &stroke_hex, sw, 1.0, &dash_attr);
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
                    let paths = sketch_line(s, e, el.id, 1.0);
                    write_polylines_path(out, &paths, &stroke_hex, sw, 1.0, &dash_attr);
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
                    seed: el.id ^ 0x101,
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
                    seed: el.id ^ 0x202,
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
        },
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
            write_filled_shape(out, &el.kind, &tint.to_hex(), tint.a);
        }
        FillStyle::Card => {
            let card = CanvasColor::card_fill_rgba(dark);
            write_filled_shape(out, &el.kind, &card.to_hex(), 1.0);
        }
        FillStyle::Solid => {
            write_filled_shape(out, &el.kind, stroke_hex, 1.0);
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

fn write_filled_shape(out: &mut String, kind: &ElementKind, fill_hex: &str, fill_opacity: f32) {
    let op_attr = if fill_opacity < 0.999 {
        format!(r#" fill-opacity="{}""#, fmt_alpha(fill_opacity))
    } else {
        String::new()
    };
    match kind {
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
        let pts = points_attr(&geom.points);
        let _ = writeln!(
            out,
            r#"<polygon points="{pts}" fill="{}" stroke="{}" stroke-width="{}" stroke-linejoin="round"/>"#,
            stroke.hex,
            stroke.hex,
            fmt_num((stroke.width * 0.5).max(1.0)),
        );
    } else if stroke.feel == StrokeFeel::Sketch {
        let strokes = sketch_open_arrowhead(tip, from, stroke.width, stroke.seed);
        write_polylines_path(out, &strokes, stroke.hex, stroke.width, 1.0, "");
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

#[derive(Clone, Copy)]
struct ArrowStroke<'a> {
    width: f32,
    hex: &'a str,
    feel: StrokeFeel,
    seed: u64,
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

/// Rejects dangerous SVG elements (`<script>`, `<foreignObject>`, `<image>`, `<feImage>`),
/// matched case-insensitively on tag boundaries.
fn find_unsafe_tag(svg: &str) -> Option<&'static str> {
    const FORBIDDEN: [&str; 4] = ["script", "foreignobject", "image", "feimage"];
    let bytes = svg.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'/' {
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
            for forbidden in FORBIDDEN {
                if name.eq_ignore_ascii_case(forbidden) {
                    return Some(forbidden);
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    None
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
}
