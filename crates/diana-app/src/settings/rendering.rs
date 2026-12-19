use super::*;

impl SettingsView {
    pub(super) fn render_rendering(
        &mut self,
        mut content: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let dark = cx.theme().is_dark();
        let lh = line_height(cx);
        let typo = editor_typography(cx);
        let list_spacing_control = Self::stepper(
            "list-spacing-less",
            "list-spacing-more",
            format!("{}px", typo.rhythm.list_item_spacing.round() as i32),
            |cx| {
                set_list_item_spacing(
                    typography(cx).list_item_spacing - LIST_ITEM_SPACING_STEP,
                    cx,
                )
            },
            |cx| {
                set_list_item_spacing(
                    typography(cx).list_item_spacing + LIST_ITEM_SPACING_STEP,
                    cx,
                )
            },
            cx,
        );
        content = content
            .child(Self::section(
                Some(tr("list_style")),
                vec![
                    list_style_previews(typo.rhythm, cx).into_any_element(),
                    Self::row(
                        tr("list_item_spacing"),
                        tr("list_item_spacing_hint"),
                        list_spacing_control,
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ))
            .child(Self::section(
                None,
                vec![Self::highlight_row(dark, lh, cx).into_any_element()],
                cx,
            ))
            .child(Self::section(
                None,
                vec![Self::link_card_row(cx).into_any_element()],
                cx,
            ))
            .child(Self::section(
                Some(tr("canvas_rendering_title")),
                Self::canvas_style_rows(dark, cx),
                cx,
            ));
        content
    }

    fn highlight_row(dark: bool, lh: f32, cx: &App) -> impl IntoElement {
        let t = cx.theme();
        let active_style = highlight_style(cx);
        let active_color = highlight_color(cx);

        let color_dots = h_flex().items_center().gap_1().flex_none().children(
            HighlightColor::ALL.iter().copied().map(|color| {
                let label = tr(match color {
                    HighlightColor::Mint => "hl_color_mint",
                    HighlightColor::Teal => "hl_color_teal",
                    HighlightColor::Rose => "hl_color_rose",
                    HighlightColor::Lavender => "hl_color_lavender",
                    HighlightColor::Sky => "hl_color_sky",
                    HighlightColor::Warm => "hl_color_warm",
                    HighlightColor::Peach => "hl_color_peach",
                });
                let swatch = color.swatch();
                let ring = if active_color == color {
                    swatch
                } else {
                    gpui::hsla(0.0, 0.0, 0.0, 0.0)
                };
                Button::new(format!("hl-color-{}", color.id()))
                    .ghost()
                    .xsmall()
                    .rounded_full()
                    .w(px(22.0))
                    .h(px(22.0))
                    .p_0()
                    .tooltip(label)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.0))
                            .rounded_full()
                            .border_2()
                            .border_color(ring)
                            .child(div().size(px(12.0)).rounded_full().bg(swatch)),
                    )
                    .on_click(move |_, _, cx| set_highlight_color(color, cx))
            }),
        );

        let preview = div()
            .px_3p5()
            .py_2p5()
            .rounded(t.radius)
            .border_1()
            .border_color(t.border)
            .bg(t.background)
            .text_sm()
            .text_color(t.foreground)
            .child(HighlightPreview::new(
                tr("highlight_preview_sample"),
                active_style,
                active_color,
                dark,
                lh,
            ));

        let style_buttons =
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(HighlightStyle::ALL.iter().copied().map(|style| {
                    let label = tr(match style {
                        HighlightStyle::Flat => "hl_style_flat",
                        HighlightStyle::Pill => "hl_style_pill",
                        HighlightStyle::HalfStroke => "hl_style_half_stroke",
                        HighlightStyle::TintUnderline => "hl_style_tint_underline",
                        HighlightStyle::Underline => "hl_style_underline",
                        HighlightStyle::Wavy => "hl_style_wavy",
                        HighlightStyle::Badge => "hl_style_badge",
                        HighlightStyle::DualStroke => "hl_style_dual_stroke",
                        HighlightStyle::SketchBrush => "hl_style_sketch_brush",
                        HighlightStyle::SketchDouble => "hl_style_sketch_double",
                        HighlightStyle::SketchCircle => "hl_style_sketch_circle",
                    });
                    Button::new(format!("hl-style-{}", style.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(active_style == style)
                        .on_click(move |_, _, cx| set_highlight_style(style, cx))
                }));

        v_flex()
            .gap_3()
            .py_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child(tr("highlight")))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(tr("highlight_hint")),
                            ),
                    )
                    .child(color_dots),
            )
            .child(preview)
            .child(style_buttons)
    }

    fn link_card_row(cx: &App) -> impl IntoElement {
        let t = cx.theme();
        let active_style = card_style(cx);

        let style_buttons = div().flex().flex_wrap().gap_1().children(
            diana_core::card::CardStyle::ALL
                .iter()
                .copied()
                .map(|style| {
                    let label = tr(match style {
                        diana_core::card::CardStyle::Classic => "card_style_classic",
                        diana_core::card::CardStyle::Compact => "card_style_compact",
                        diana_core::card::CardStyle::Banner => "card_style_banner",
                        diana_core::card::CardStyle::Media => "card_style_media",
                        diana_core::card::CardStyle::Minimal => "card_style_minimal",
                    });
                    Button::new(format!("card-style-{}", style.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(active_style == style)
                        .on_click(move |_, _, cx| set_card_style(style, cx))
                }),
        );

        v_flex()
            .gap_3()
            .py_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child(tr("card_style_title")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(tr("card_style_hint")),
                    ),
            )
            .child(style_buttons)
            .child(crate::editor::link_card_preview(
                active_style,
                tr("card_preview_title"),
                tr("card_preview_description"),
                editor_code_font(cx),
                crate::workspace::editor_palette(cx),
            ))
    }

    fn canvas_style_rows(dark: bool, cx: &App) -> Vec<gpui::AnyElement> {
        let stroke_feel = canvas_stroke_feel(cx);
        let stroke_brush = canvas_stroke_brush(cx);
        let frame_style = canvas_frame_style(cx);

        let stroke_feel_control = Self::segmented_box(cx).children(
            [
                diana_core::canvas::StrokeFeel::Crisp,
                diana_core::canvas::StrokeFeel::Sketch,
            ]
            .into_iter()
            .map(|feel| {
                let label = tr(match feel {
                    diana_core::canvas::StrokeFeel::Crisp => "canvas_stroke_feel_crisp",
                    diana_core::canvas::StrokeFeel::Sketch => "canvas_stroke_feel_sketch",
                });
                Button::new(format!("canvas-stroke-feel-{}", feel.as_str()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(stroke_feel == feel)
                    .on_click(move |_, _, cx| {
                        set_canvas_stroke_feel(feel, cx);
                    })
            }),
        );

        let stroke_brush_control = Self::segmented_box(cx).children(
            diana_core::canvas::StrokeBrush::ALL
                .iter()
                .copied()
                .map(|brush| {
                    let label = tr(match brush {
                        diana_core::canvas::StrokeBrush::Default => "canvas_stroke_brush_default",
                        diana_core::canvas::StrokeBrush::Crayon => "canvas_stroke_brush_crayon",
                        diana_core::canvas::StrokeBrush::OilPastel => {
                            "canvas_stroke_brush_oil_pastel"
                        }
                        diana_core::canvas::StrokeBrush::Marker => "canvas_stroke_brush_marker",
                    });
                    Button::new(format!("canvas-stroke-brush-{}", brush.as_str()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(stroke_brush == brush)
                        .on_click(move |_, _, cx| {
                            set_canvas_stroke_brush(brush, cx);
                        })
                }),
        );

        let frame_style_control = Self::segmented_box(cx).children(
            crate::editor::CanvasFrameStyle::ALL
                .iter()
                .copied()
                .map(|style| {
                    let label = tr(match style {
                        crate::editor::CanvasFrameStyle::Card => "canvas_frame_card",
                        crate::editor::CanvasFrameStyle::DottedCard => "canvas_frame_dotted_card",
                        crate::editor::CanvasFrameStyle::DottedFlat => "canvas_frame_dotted_flat",
                        crate::editor::CanvasFrameStyle::Tint => "canvas_frame_tint",
                    });
                    Button::new(format!("canvas-frame-style-{}", style.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(frame_style == style)
                        .on_click(move |_, _, cx| {
                            set_canvas_frame_style(style, cx);
                        })
                }),
        );

        let preview = Self::canvas_style_preview(stroke_feel, stroke_brush, frame_style, dark, cx);

        vec![
            preview.into_any_element(),
            Self::row(
                tr("canvas_stroke_feel"),
                tr("canvas_stroke_feel_hint"),
                stroke_feel_control,
                cx,
            )
            .into_any_element(),
            Self::row(
                tr("canvas_stroke_brush"),
                tr("canvas_stroke_brush_hint"),
                stroke_brush_control,
                cx,
            )
            .into_any_element(),
            Self::row(
                tr("canvas_frame_style"),
                tr("canvas_frame_style_hint"),
                frame_style_control,
                cx,
            )
            .into_any_element(),
        ]
    }

    fn canvas_style_preview(
        stroke_feel: diana_core::canvas::StrokeFeel,
        stroke_brush: diana_core::canvas::StrokeBrush,
        frame_style: crate::editor::CanvasFrameStyle,
        dark: bool,
        cx: &App,
    ) -> impl IntoElement {
        let t = cx.theme();
        let palette = crate::workspace::editor_palette(cx);

        div().py_3().child(
            div()
                .w_full()
                .p_3()
                .rounded(t.radius)
                .border_1()
                .border_color(t.border)
                .bg(palette.background)
                .child(
                    gpui::canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            paint_canvas_style_preview(
                                bounds,
                                stroke_feel,
                                stroke_brush,
                                frame_style,
                                dark,
                                palette,
                                window,
                            );
                        },
                    )
                    .w_full()
                    .h(px(124.0)),
                ),
        )
    }
}

fn paint_canvas_style_preview(
    bounds: gpui::Bounds<gpui::Pixels>,
    stroke_feel: diana_core::canvas::StrokeFeel,
    stroke_brush: diana_core::canvas::StrokeBrush,
    frame_style: crate::editor::CanvasFrameStyle,
    dark: bool,
    palette: crate::editor::Palette,
    window: &mut gpui::Window,
) {
    use crate::editor::CanvasFrameStyle;
    use diana_core::canvas::{
        ArrowHead, CanvasColor, CanvasElement, CornerRadius, ElementKind, ElementStyle, FillStyle,
        Rgba as CanvasRgba, StrokeBrush, StrokeFeel, StrokePass, StrokeStyle, StrokeWidth, Vec2,
        arrowhead_geometry, build_brush_geometry, connector_trimmed_endpoints,
        element_fill_polygon, element_stroke_passes, generate_fill_geometry,
        geometry::{ellipse_outline_polyline, sketch_open_arrowhead_passes},
    };
    use gpui::{
        BorderStyle, BoxShadow, Corners, Edges, PathBuilder, Point, fill, hsla, point, quad, size,
    };

    let radii = Corners::all(px(8.0));

    // 1. Embedded frame surface (mirrors editor/paint/document.rs).
    if matches!(
        frame_style,
        CanvasFrameStyle::Card | CanvasFrameStyle::DottedCard
    ) {
        window.paint_drop_shadows(
            bounds,
            radii,
            &[BoxShadow {
                color: hsla(0.0, 0.0, 0.0, if dark { 0.34 } else { 0.09 }),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(6.0),
                spread_radius: px(0.0),
                inset: false,
            }],
        );
    }
    let surface_bg = match frame_style {
        CanvasFrameStyle::Tint => palette.background.blend(palette.code_block_background),
        CanvasFrameStyle::Card | CanvasFrameStyle::DottedCard | CanvasFrameStyle::DottedFlat => {
            palette.canvas_card_background
        }
    };
    let mut surface_quad = fill(bounds, surface_bg);
    surface_quad.corner_radii = radii;
    window.paint_quad(surface_quad);

    if matches!(
        frame_style,
        CanvasFrameStyle::DottedCard | CanvasFrameStyle::DottedFlat
    ) {
        let step = 16.0_f32;
        let inset = 10.0_f32;
        let inner_w = (f32::from(bounds.size.width) - inset * 2.0).max(0.0);
        let inner_h = (f32::from(bounds.size.height) - inset * 2.0).max(0.0);
        let cols = (inner_w / step).floor() as usize + 1;
        let rows = (inner_h / step).floor() as usize + 1;
        if inner_w > 0.0 && inner_h > 0.0 && cols.saturating_mul(rows) <= 2_000 {
            let dot_r = 1.0_f32;
            let dot_d = px(dot_r * 2.0);
            let dot_color = palette.canvas_dot_color;
            for r in 0..rows {
                let y = bounds.origin.y + px(inset + r as f32 * step);
                for c in 0..cols {
                    let x = bounds.origin.x + px(inset + c as f32 * step);
                    let mut dot = fill(
                        gpui::Bounds::new(point(x - px(dot_r), y - px(dot_r)), size(dot_d, dot_d)),
                        dot_color,
                    );
                    dot.corner_radii = Corners::all(px(dot_r));
                    window.paint_quad(dot);
                }
            }
        }
    }

    // 2. Sample diagram centered in the frame using the active StrokeFeel.
    let diag_w = 340.0_f32;
    let diag_h = 80.0_f32;
    let scale = ((f32::from(bounds.size.width) - 28.0) / diag_w)
        .min((f32::from(bounds.size.height) - 20.0) / diag_h)
        .clamp(0.45, 1.15);
    let ox = f32::from(bounds.origin.x) + (f32::from(bounds.size.width) - diag_w * scale) * 0.5;
    let oy = f32::from(bounds.origin.y) + (f32::from(bounds.size.height) - diag_h * scale) * 0.5;
    let to_screen =
        |v: Vec2| -> Point<gpui::Pixels> { point(px(ox + v.x * scale), px(oy + v.y * scale)) };
    let rgba_to_hsla = |rgba: CanvasRgba| -> gpui::Hsla {
        let (r, g, b, a) = rgba.to_f32_tuple();
        gpui::Hsla::from(gpui::Rgba { r, g, b, a })
    };

    let sample_elements = [
        CanvasElement::new(
            1,
            ElementKind::Rect {
                origin: Vec2::new(4.0, 14.0),
                size: Vec2::new(88.0, 52.0),
                radius: CornerRadius::default(),
            },
            ElementStyle {
                stroke: CanvasColor::Blue,
                fill: FillStyle::Tint,
                stroke_width: StrokeWidth::Medium,
                stroke_style: StrokeStyle::Solid,
                opacity: 1.0,
            },
        ),
        CanvasElement::new(
            2,
            ElementKind::Diamond {
                origin: Vec2::new(134.0, 6.0),
                size: Vec2::new(72.0, 68.0),
            },
            ElementStyle {
                stroke: CanvasColor::Teal,
                fill: FillStyle::Hatch,
                stroke_width: StrokeWidth::Medium,
                stroke_style: StrokeStyle::Solid,
                opacity: 1.0,
            },
        ),
        CanvasElement::new(
            3,
            ElementKind::Ellipse {
                origin: Vec2::new(248.0, 14.0),
                size: Vec2::new(88.0, 52.0),
            },
            ElementStyle {
                stroke: CanvasColor::Amber,
                fill: FillStyle::Tint,
                stroke_width: StrokeWidth::Medium,
                stroke_style: StrokeStyle::Solid,
                opacity: 1.0,
            },
        ),
        CanvasElement::new(
            4,
            ElementKind::Connector {
                start: Vec2::new(94.0, 40.0),
                end: Vec2::new(132.0, 40.0),
                start_head: ArrowHead::None,
                end_head: ArrowHead::OpenV,
                start_binding: None,
                end_binding: None,
            },
            ElementStyle {
                stroke: CanvasColor::Ink,
                fill: FillStyle::None,
                stroke_width: StrokeWidth::Medium,
                stroke_style: StrokeStyle::Solid,
                opacity: 1.0,
            },
        ),
        CanvasElement::new(
            5,
            ElementKind::Connector {
                start: Vec2::new(208.0, 40.0),
                end: Vec2::new(246.0, 40.0),
                start_head: ArrowHead::None,
                end_head: ArrowHead::OpenV,
                start_binding: None,
                end_binding: None,
            },
            ElementStyle {
                stroke: CanvasColor::Ink,
                fill: FillStyle::None,
                stroke_width: StrokeWidth::Medium,
                stroke_style: StrokeStyle::Solid,
                opacity: 1.0,
            },
        ),
    ];

    let paint_polylines =
        |lines: &[Vec<Vec2>], width: f32, color: gpui::Hsla, window: &mut gpui::Window| {
            for line in lines {
                if line.len() < 2 {
                    continue;
                }
                let mut pb = PathBuilder::stroke(px(width.max(1.0)));
                pb.move_to(to_screen(line[0]));
                for &pt in &line[1..] {
                    pb.line_to(to_screen(pt));
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, color);
                }
            }
        };

    let paint_polygon = |pts: &[Vec2], color: gpui::Hsla, window: &mut gpui::Window| {
        if pts.len() < 3 {
            return;
        }
        let mut pb = PathBuilder::fill();
        pb.move_to(to_screen(pts[0]));
        for &pt in &pts[1..] {
            pb.line_to(to_screen(pt));
        }
        pb.close();
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
    };

    let paint_stroke_passes = |passes: &[StrokePass],
                               world_sw: f32,
                               base_color: gpui::Hsla,
                               seed: u64,
                               window: &mut gpui::Window| {
        if stroke_brush == StrokeBrush::Default {
            let screen_sw = (world_sw * scale).max(1.1);
            for pass in passes {
                if pass.points.len() < 2 {
                    continue;
                }
                let color = gpui::Hsla {
                    a: (base_color.a * pass.opacity_scale).clamp(0.0, 1.0),
                    ..base_color
                };
                let mut pb = PathBuilder::stroke(px((screen_sw * pass.width_scale).max(0.75)));
                pb.move_to(to_screen(pass.points[0]));
                for &pt in &pass.points[1..] {
                    pb.line_to(to_screen(pt));
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, color);
                }
            }
            return;
        }
        for (idx, pass) in passes.iter().enumerate() {
            if pass.points.len() < 2 {
                continue;
            }
            if matches!(stroke_brush, StrokeBrush::Crayon | StrokeBrush::OilPastel)
                && !pass.is_primary()
            {
                continue;
            }
            let pass_world_sw = (world_sw * pass.width_scale).max(0.6);
            let geom = build_brush_geometry(
                &pass.points,
                pass_world_sw,
                stroke_brush,
                seed.wrapping_add((idx as u64).wrapping_mul(997)),
            );
            for (poly, op) in geom.polygons {
                let c = gpui::Hsla {
                    a: (base_color.a * pass.opacity_scale * op).clamp(0.0, 1.0),
                    ..base_color
                };
                paint_polygon(&poly, c, window);
            }
            for (line, ws, op) in geom.polylines {
                let sw = (pass_world_sw * ws * scale).max(0.6);
                let c = gpui::Hsla {
                    a: (base_color.a * pass.opacity_scale * op).clamp(0.0, 1.0),
                    ..base_color
                };
                paint_polylines(&[line], sw, c, window);
            }
            for (center, radius, op) in geom.dots {
                let p = to_screen(center);
                let r = (radius * scale).max(0.55);
                let c = gpui::Hsla {
                    a: (base_color.a * pass.opacity_scale * op).clamp(0.0, 1.0),
                    ..base_color
                };
                let mut dot = fill(
                    gpui::Bounds::new(
                        point(p.x - px(r), p.y - px(r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    ),
                    c,
                );
                dot.corner_radii = Corners::all(px(r * 0.35));
                window.paint_quad(dot);
            }
        }
    };

    for el in &sample_elements {
        let stroke_color = rgba_to_hsla(el.style.stroke.stroke_rgba(dark));
        let world_sw = el.style.stroke_width.px();
        let sw = (world_sw * scale).max(1.1);

        match el.style.fill {
            FillStyle::Tint => {
                let tint = rgba_to_hsla(el.style.stroke.tint_rgba(dark));
                if let Some(poly) = element_fill_polygon(el, stroke_feel) {
                    paint_polygon(&poly, tint, window);
                } else {
                    match el.kind {
                        ElementKind::Rect {
                            origin,
                            size: sz,
                            radius,
                        } => {
                            let tl = to_screen(origin);
                            let br = to_screen(Vec2::new(origin.x + sz.x, origin.y + sz.y));
                            let mut q =
                                fill(gpui::Bounds::new(tl, size(br.x - tl.x, br.y - tl.y)), tint);
                            q.corner_radii = Corners::all(px(radius.px() * scale));
                            window.paint_quad(q);
                        }
                        ElementKind::Ellipse { origin, size: sz } => {
                            let poly = ellipse_outline_polyline(origin, sz, 48);
                            paint_polygon(&poly, tint, window);
                        }
                        _ => {}
                    }
                }
            }
            FillStyle::Hatch => {
                let geom = generate_fill_geometry(el, stroke_feel);
                if !geom.strokes.is_empty() {
                    paint_polylines(
                        &geom.strokes,
                        (geom.stroke_width * scale).max(0.8),
                        stroke_color.opacity(geom.alpha),
                        window,
                    );
                }
            }
            _ => {}
        }

        let passes = element_stroke_passes(el, stroke_feel);
        paint_stroke_passes(&passes, world_sw, stroke_color, el.id, window);

        if let ElementKind::Connector {
            start,
            end,
            end_head,
            ..
        } = el.kind
        {
            let (shaft_start, _) =
                connector_trimmed_endpoints(start, end, ArrowHead::None, end_head, world_sw);
            if let Some(geom) = arrowhead_geometry(end, shaft_start, end_head, world_sw) {
                if geom.filled {
                    paint_polygon(&geom.points, stroke_color, window);
                } else if stroke_brush != StrokeBrush::Default || stroke_feel == StrokeFeel::Sketch
                {
                    let head_passes = if stroke_feel == StrokeFeel::Sketch {
                        sketch_open_arrowhead_passes(
                            end,
                            shaft_start,
                            world_sw,
                            el.id.wrapping_mul(31),
                        )
                    } else {
                        vec![
                            StrokePass::primary(vec![geom.points[0], geom.points[1]]),
                            StrokePass::primary(vec![geom.points[1], geom.points[2]]),
                        ]
                    };
                    paint_stroke_passes(
                        &head_passes,
                        world_sw,
                        stroke_color,
                        el.id.wrapping_mul(31),
                        window,
                    );
                } else {
                    paint_polylines(&[geom.points], sw, stroke_color, window);
                }
            }
        }
    }

    // 3. Subtle 1px frame border (matches editor/paint/document.rs).
    window.paint_quad(quad(
        bounds,
        radii,
        gpui::transparent_black(),
        Edges::all(px(1.0)),
        palette.image_border,
        BorderStyle::Solid,
    ));
}
