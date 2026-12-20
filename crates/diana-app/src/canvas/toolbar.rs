//! Layout 3 (Minimal Focus) floating pills, style popover, contextual mini-bar, and unsaved
//! confirmation dialog for [`CanvasView`].

use diana_core::canvas::{
    AlignOp, ArrowHead, CanvasColor, CornerRadius, DistributeOp, ElementKind, FillStyle,
    StrokeStyle, StrokeWidth, Vec2,
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        tooltip::Tooltip,
        v_flex,
    },
    prelude::FluentBuilder as _,
};

use crate::{i18n::tr, popover};

use super::{
    CanvasEvent, CanvasHostMode, CanvasTool, CanvasView, DragState, GridMode, SELECTION_PAD_PX,
    arrow_label_key, color_label_key, fill_label_key, radius_label_key, rgba_to_hsla,
    width_label_key,
};

const PILL_RADIUS: f32 = 10.0;
const OPACITY_PRESETS: [f32; 4] = [0.25, 0.5, 0.75, 1.0];

impl CanvasView {
    /// Applies the Layout 3 translucent pill chrome (`popover/94%`, `1 px` border, soft shadow).
    fn pill_container(id: &'static str, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let t = cx.theme();
        let dark = t.is_dark();
        h_flex()
            .id(id)
            .items_center()
            .gap_0p5()
            .px_1p5()
            .py_1()
            .rounded(px(PILL_RADIUS))
            .bg(t.popover.opacity(0.94))
            .border_1()
            .border_color(popover::border_color(cx))
            .shadow(popover::menu_shadows(dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }

    fn pill_divider(cx: &Context<Self>) -> gpui::Div {
        div().w(px(1.0)).h(px(18.0)).mx_1().bg(cx.theme().border)
    }

    /// Top-center compact tool pill: `Select`, `Hand` | `Pen..Eraser` | `Style` trigger.
    pub(crate) fn render_top_center_pill(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let dark = cx.theme().is_dark();
        let active_dot = rgba_to_hsla(self.current_style.stroke.stroke_rgba(dark));
        let style_open = self.style_popover_open;
        let current_tool = self.tool;

        let tool_btn = |id: &'static str,
                        tool: CanvasTool,
                        icon: IconName,
                        tip_key: &'static str,
                        cx: &mut Context<Self>| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .selected(current_tool == tool)
                .tooltip(tr(tip_key))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_tool(tool, cx);
                }))
        };

        div()
            .absolute()
            .top(px(14.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                Self::pill_container("canvas-tool-pill", cx)
                    .child(tool_btn(
                        "tool-select",
                        CanvasTool::Select,
                        IconName::MousePointer2,
                        "canvas_tool_select",
                        cx,
                    ))
                    .child(tool_btn(
                        "tool-hand",
                        CanvasTool::Hand,
                        IconName::Hand,
                        "canvas_tool_hand",
                        cx,
                    ))
                    .child(Self::pill_divider(cx))
                    .child(tool_btn(
                        "tool-pen",
                        CanvasTool::Pen,
                        IconName::Pencil,
                        "canvas_tool_pen",
                        cx,
                    ))
                    .child(tool_btn(
                        "tool-highlighter",
                        CanvasTool::Highlighter,
                        IconName::Highlighter,
                        "canvas_tool_highlighter",
                        cx,
                    ))
                    .child(tool_btn(
                        "tool-rect",
                        CanvasTool::Rect,
                        IconName::Square,
                        "canvas_tool_rect",
                        cx,
                    ))
                    .child(tool_btn(
                        "tool-ellipse",
                        CanvasTool::Ellipse,
                        IconName::Circle,
                        "canvas_tool_ellipse",
                        cx,
                    ))
                    .child(tool_btn(
                        "tool-diamond",
                        CanvasTool::Diamond,
                        IconName::Diamond,
                        "canvas_tool_diamond",
                        cx,
                    ))
                    .child(tool_btn(
                        "tool-line",
                        CanvasTool::Line,
                        IconName::Minus,
                        "canvas_tool_line",
                        cx,
                    ))
                    .child(tool_btn(
                        "tool-arrow",
                        CanvasTool::Arrow,
                        IconName::ArrowUpRight,
                        "canvas_tool_arrow",
                        cx,
                    ))
                    .child(tool_btn(
                        "tool-text",
                        CanvasTool::Text,
                        IconName::Type,
                        "canvas_tool_text",
                        cx,
                    ))
                    .child(tool_btn(
                        "tool-text-card",
                        CanvasTool::TextCard,
                        IconName::StickyNote,
                        "canvas_tool_text_card",
                        cx,
                    ))
                    .when(self.host_mode == CanvasHostMode::Embedded, |d| {
                        d.child(
                            Button::new("tool-note-card")
                                .ghost()
                                .xsmall()
                                .icon(IconName::FileText)
                                .selected(self.note_picker_open)
                                .tooltip(tr("canvas_tool_note_card"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_note_picker(window, cx);
                                })),
                        )
                    })
                    .child(tool_btn(
                        "tool-eraser",
                        CanvasTool::Eraser,
                        IconName::Eraser,
                        "canvas_tool_eraser",
                        cx,
                    ))
                    .child(Self::pill_divider(cx))
                    .child(
                        div()
                            .id("canvas-style-trigger")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .px_2()
                            .h(px(26.0))
                            .rounded(px(6.0))
                            .text_xs()
                            .cursor_pointer()
                            .when(style_open, |d| d.bg(cx.theme().sidebar_accent))
                            .hover(|d| d.bg(cx.theme().list_hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.context_menu_pos = None;
                                this.style_popover_open = !this.style_popover_open;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .size(px(12.0))
                                    .rounded(px(6.0))
                                    .bg(active_dot)
                                    .border_1()
                                    .border_color(cx.theme().border),
                            )
                            .child(tr("canvas_style")),
                    ),
            )
    }

    /// Full style popover anchored directly below the top-center tool pill.
    pub(crate) fn render_style_popover(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let dark = t.is_dark();
        let muted = t.muted_foreground;
        let border = t.border;
        let accent_bg = t.sidebar_accent;
        let hover_bg = t.list_hover;
        let has_selection = !self.selected.is_empty();

        let section_title = |key: &'static str| div().text_xs().text_color(muted).child(tr(key));

        // 1. 8 Semantic color swatches
        let colors_row = h_flex().gap_1p5().items_center().children(
            CanvasColor::PALETTE.iter().enumerate().map(|(i, col)| {
                let is_active = self.current_style.stroke == *col;
                let swatch = rgba_to_hsla(col.stroke_rgba(dark));
                let col_clone = col.clone();
                div()
                    .id(("style-color", i))
                    .size(px(22.0))
                    .rounded(px(11.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(is_active, |d| d.border_2().border_color(t.primary))
                    .when(!is_active, |d| d.border_1().border_color(border))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_color(col_clone.clone(), cx);
                    }))
                    .tooltip(move |window, cx| {
                        Tooltip::new(tr(color_label_key(&CanvasColor::PALETTE[i])))
                            .build(window, cx)
                    })
                    .child(div().size(px(14.0)).rounded(px(7.0)).bg(swatch))
            }),
        );

        // 2. All 9 Fill styles in a compact 3x3 wrapping grid
        let fills_grid =
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(FillStyle::ALL.into_iter().enumerate().map(|(i, fill)| {
                    let active = self.current_style.fill == fill;
                    div()
                        .id(("style-fill", i))
                        .px_2()
                        .py_0p5()
                        .rounded(px(6.0))
                        .text_xs()
                        .cursor_pointer()
                        .border_1()
                        .border_color(if active { t.primary } else { border })
                        .when(active, |d| d.bg(accent_bg))
                        .when(!active, |d| d.hover(move |d| d.bg(hover_bg)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_fill(fill, cx);
                        }))
                        .child(tr(fill_label_key(fill)))
                }));

        // 3. Corner radius (4 options)
        let radius_row = h_flex()
            .gap_1()
            .children(CornerRadius::ALL.into_iter().enumerate().map(|(i, r)| {
                let active = self.current_radius == r;
                Button::new(("style-radius", i))
                    .ghost()
                    .xsmall()
                    .selected(active)
                    .label(tr(radius_label_key(r)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_corner_radius(r, cx);
                    }))
            }));

        // 4. Stroke width (3 options) + Stroke style (Solid / Dashed)
        let stroke_row = h_flex()
            .gap_1()
            .items_center()
            .children(StrokeWidth::ALL.into_iter().enumerate().map(|(i, w)| {
                let active = self.current_style.stroke_width == w;
                Button::new(("style-width", i))
                    .ghost()
                    .xsmall()
                    .selected(active)
                    .label(tr(width_label_key(w)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_stroke_width(w, cx);
                    }))
            }))
            .child(div().w(px(1.0)).h(px(16.0)).mx_1().bg(border))
            .child(
                Button::new("style-solid")
                    .ghost()
                    .xsmall()
                    .selected(self.current_style.stroke_style == StrokeStyle::Solid)
                    .label(tr("canvas_stroke_solid"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.apply_stroke_style(StrokeStyle::Solid, cx);
                    })),
            )
            .child(
                Button::new("style-dashed")
                    .ghost()
                    .xsmall()
                    .selected(self.current_style.stroke_style == StrokeStyle::Dashed)
                    .label(tr("canvas_stroke_dashed"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.apply_stroke_style(StrokeStyle::Dashed, cx);
                    })),
            );

        // 5. Start & End Arrowheads (4 options each)
        let start_arrows = h_flex()
            .gap_1()
            .children(ArrowHead::ALL.into_iter().enumerate().map(|(i, head)| {
                Button::new(("style-start-arrow", i))
                    .ghost()
                    .xsmall()
                    .selected(self.current_start_head == head)
                    .label(tr(arrow_label_key(head)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_start_head(head, cx);
                    }))
            }));
        let end_arrows = h_flex()
            .gap_1()
            .children(ArrowHead::ALL.into_iter().enumerate().map(|(i, head)| {
                Button::new(("style-end-arrow", i))
                    .ghost()
                    .xsmall()
                    .selected(self.current_end_head == head)
                    .label(tr(arrow_label_key(head)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_end_head(head, cx);
                    }))
            }));

        // 6. Opacity presets
        let current_op = self.current_style.clamped_opacity();
        let opacity_row = h_flex()
            .gap_1()
            .children(OPACITY_PRESETS.into_iter().enumerate().map(|(i, op)| {
                let active = (current_op - op).abs() < 0.08;
                Button::new(("style-opacity", i))
                    .ghost()
                    .xsmall()
                    .selected(active)
                    .label(format!("{}%", (op * 100.0).round() as i32))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_opacity(op, cx);
                    }))
            }));

        // 7. Grid mode (Dots / Lines / None) + Snap to grid toggle
        let grid_row = h_flex()
            .gap_1()
            .items_center()
            .children(
                [
                    (GridMode::Dots, "canvas_grid_dots"),
                    (GridMode::Lines, "canvas_grid_lines"),
                    (GridMode::None, "canvas_grid_none"),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (mode, key))| {
                    Button::new(("style-grid", i))
                        .ghost()
                        .xsmall()
                        .selected(self.grid_mode == mode)
                        .label(tr(key))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.grid_mode = mode;
                            cx.notify();
                        }))
                }),
            )
            .child(div().flex_1())
            .child(
                Button::new("style-snap-grid")
                    .ghost()
                    .xsmall()
                    .selected(self.snap_to_grid)
                    .label(tr("canvas_snap_grid"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.snap_to_grid = !this.snap_to_grid;
                        cx.notify();
                    })),
            );

        // 8. Align & Distribute (enabled on multi-selection)
        let can_align = self.selected.len() >= 2;
        let can_distribute = self.selected.len() >= 3;
        let align_row = h_flex()
            .gap_0p5()
            .items_center()
            .children(
                [
                    (
                        "style-align-left",
                        AlignOp::Left,
                        IconName::AlignStartVertical,
                        "canvas_align_left",
                    ),
                    (
                        "style-align-center-h",
                        AlignOp::CenterH,
                        IconName::AlignCenterVertical,
                        "canvas_align_center_h",
                    ),
                    (
                        "style-align-right",
                        AlignOp::Right,
                        IconName::AlignEndVertical,
                        "canvas_align_right",
                    ),
                    (
                        "style-align-top",
                        AlignOp::Top,
                        IconName::AlignStartHorizontal,
                        "canvas_align_top",
                    ),
                    (
                        "style-align-center-v",
                        AlignOp::CenterV,
                        IconName::AlignCenterHorizontal,
                        "canvas_align_center_v",
                    ),
                    (
                        "style-align-bottom",
                        AlignOp::Bottom,
                        IconName::AlignEndHorizontal,
                        "canvas_align_bottom",
                    ),
                ]
                .into_iter()
                .map(|(id, op, icon, tip)| {
                    Button::new(id)
                        .ghost()
                        .xsmall()
                        .icon(icon)
                        .tooltip(tr(tip))
                        .disabled(!can_align)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.align_selected(op, cx);
                        }))
                }),
            )
            .child(Self::pill_divider(cx))
            .child(
                Button::new("style-dist-h")
                    .ghost()
                    .xsmall()
                    .icon(IconName::AlignHorizontalDistributeCenter)
                    .tooltip(tr("canvas_distribute_h"))
                    .disabled(!can_distribute)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.distribute_selected(DistributeOp::Horizontal, cx);
                    })),
            )
            .child(
                Button::new("style-dist-v")
                    .ghost()
                    .xsmall()
                    .icon(IconName::AlignVerticalDistributeCenter)
                    .tooltip(tr("canvas_distribute_v"))
                    .disabled(!can_distribute)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.distribute_selected(DistributeOp::Vertical, cx);
                    })),
            );

        // 9. Group, Duplicate, Layer Front/Back & Delete
        let is_grouped = self.selection_has_group();
        let layer_row = h_flex()
            .gap_0p5()
            .items_center()
            .child(
                Button::new("style-group")
                    .ghost()
                    .xsmall()
                    .icon(if is_grouped {
                        IconName::Ungroup
                    } else {
                        IconName::Group
                    })
                    .tooltip(tr(if is_grouped {
                        "canvas_ungroup"
                    } else {
                        "canvas_group"
                    }))
                    .disabled(!is_grouped && !can_align)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_grouped {
                            this.ungroup_selected(cx);
                        } else {
                            this.group_selected(cx);
                        }
                    })),
            )
            .child(
                Button::new("style-duplicate")
                    .ghost()
                    .xsmall()
                    .icon(IconName::CopyPlus)
                    .tooltip(tr("canvas_duplicate"))
                    .disabled(!has_selection)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.duplicate_selected(cx);
                    })),
            )
            .child(Self::pill_divider(cx))
            .child(
                Button::new("style-bring-front")
                    .ghost()
                    .xsmall()
                    .icon(IconName::BringToFront)
                    .tooltip(tr("canvas_bring_front"))
                    .disabled(!has_selection)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.bring_selected_to_front(cx);
                    })),
            )
            .child(
                Button::new("style-send-back")
                    .ghost()
                    .xsmall()
                    .icon(IconName::SendToBack)
                    .tooltip(tr("canvas_send_back"))
                    .disabled(!has_selection)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.send_selected_to_back(cx);
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("style-delete")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Trash)
                    .tooltip(tr("canvas_delete"))
                    .disabled(!has_selection)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.delete_selected(cx);
                    })),
            );

        div()
            .absolute()
            .top(px(58.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                popover::surface(
                    v_flex()
                        .id("canvas-style-popover")
                        .w(px(300.0))
                        .p_3()
                        .gap_2p5()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                    cx,
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(section_title("canvas_color"))
                        .child(colors_row),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(section_title("canvas_fill"))
                        .child(fills_grid),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(section_title("canvas_stroke_width"))
                        .child(stroke_row),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(section_title("canvas_radius"))
                        .child(radius_row),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(section_title("canvas_arrow_start"))
                        .child(start_arrows),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(section_title("canvas_arrow_end"))
                        .child(end_arrows),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(section_title("canvas_opacity"))
                        .child(opacity_row),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(section_title("canvas_grid"))
                        .child(grid_row),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(section_title("canvas_align"))
                        .child(align_row),
                )
                .child(div().h(px(1.0)).w_full().bg(border))
                .child(layer_row),
            )
    }

    /// Top-right compact action pill: Copy PNG, Fullscreen toggle, Save (+ amber dirty dot), Close.
    pub(crate) fn render_top_right_pill(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let dirty = self.is_dirty();
        let fullscreen = self.fullscreen;
        let copied = self.copied_png;
        let amber_dot = rgba_to_hsla(CanvasColor::Amber.stroke_rgba(cx.theme().is_dark()));
        let save_label = if self.target_path.is_some() {
            tr("canvas_save")
        } else {
            tr("canvas_save_insert")
        };

        let is_modal = self.host_mode == CanvasHostMode::Modal;
        div().absolute().top(px(14.0)).right(px(14.0)).child(
            Self::pill_container("canvas-action-pill", cx)
                .child(
                    Button::new("canvas-copy-png")
                        .ghost()
                        .xsmall()
                        .icon(if copied {
                            IconName::Check
                        } else {
                            IconName::Copy
                        })
                        .tooltip(if copied {
                            tr("canvas_copied_png")
                        } else {
                            tr("canvas_copy_png")
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.copy_as_png(cx);
                        })),
                )
                .when(is_modal, |d| {
                    d.child(
                        Button::new("canvas-fullscreen")
                            .ghost()
                            .xsmall()
                            .icon(if fullscreen {
                                IconName::Minimize2
                            } else {
                                IconName::Maximize2
                            })
                            .tooltip(if fullscreen {
                                tr("canvas_exit_fullscreen")
                            } else {
                                tr("canvas_fullscreen")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fullscreen = !this.fullscreen;
                                cx.notify();
                            })),
                    )
                    .child(Self::pill_divider(cx))
                    .when(dirty, |d| {
                        d.child(div().size(px(7.0)).rounded(px(3.5)).mr_1().bg(amber_dot))
                    })
                    .child(
                        Button::new("canvas-save")
                            .primary()
                            .xsmall()
                            .icon(IconName::Save)
                            .label(save_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.trigger_save(cx);
                            })),
                    )
                    .child(
                        Button::new("canvas-close")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip(tr("canvas_close"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.request_close(cx);
                            })),
                    )
                }),
        )
    }

    /// Bottom-left minimal pill: Undo, Redo, Zoom percentage (click resets 100% / fits content).
    pub(crate) fn render_bottom_left_pill(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let can_undo = self.history.can_undo();
        let can_redo = self.history.can_redo();
        let zoom_pct = format!("{}%", (self.zoom * 100.0).round() as i32);

        div().absolute().bottom(px(14.0)).left(px(14.0)).child(
            Self::pill_container("canvas-viewport-pill", cx)
                .child(
                    Button::new("canvas-undo")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Undo2)
                        .tooltip(tr("canvas_undo"))
                        .disabled(!can_undo)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.undo(cx);
                        })),
                )
                .child(
                    Button::new("canvas-redo")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Redo2)
                        .tooltip(tr("canvas_redo"))
                        .disabled(!can_redo)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.redo(cx);
                        })),
                )
                .child(Self::pill_divider(cx))
                .child(
                    Button::new("canvas-zoom-out")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Minus)
                        .tooltip(tr("canvas_zoom_out"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.step_zoom(1.0 / 1.15, cx);
                        })),
                )
                .child(
                    Button::new("canvas-zoom-pct")
                        .ghost()
                        .xsmall()
                        .label(zoom_pct)
                        .tooltip(tr("canvas_zoom_reset"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reset_or_fit_zoom(cx);
                        })),
                )
                .child(
                    Button::new("canvas-zoom-in")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Plus)
                        .tooltip(tr("canvas_zoom_in"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.step_zoom(1.15, cx);
                        })),
                ),
        )
    }

    /// Contextual floating mini-bar positioned above selected element(s) (flips below near top edge).
    pub(crate) fn render_context_mini_bar(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if self.selected.is_empty()
            || self.style_popover_open
            || self.context_menu_pos.is_some()
            || self.note_picker_open
            || self.confirm_close
            || self.text_edit.is_some()
            || self.card_edit.is_some()
            || matches!(
                self.drag,
                Some(
                    DragState::Move { .. }
                        | DragState::Resize { .. }
                        | DragState::Marquee { .. }
                        | DragState::CreateFreehand { .. }
                        | DragState::CreateShape { .. }
                        | DragState::DragConnectorEndpoint { .. }
                )
            )
        {
            return None;
        }

        let bounds = self.canvas_bounds.get()?;
        let sel_bounds = self.selection_bounds()?;
        let (tl_x, tl_y) =
            self.canvas_to_local(bounds, Vec2::new(sel_bounds.left(), sel_bounds.top()));
        let (br_x, br_y) =
            self.canvas_to_local(bounds, Vec2::new(sel_bounds.right(), sel_bounds.bottom()));

        let vw = f32::from(bounds.size.width);
        let vh = f32::from(bounds.size.height);

        let has_fillable = self
            .selected
            .iter()
            .filter_map(|id| self.doc.get(*id))
            .any(|el| el.kind.is_fillable());
        let has_rect = self
            .selected
            .iter()
            .filter_map(|id| self.doc.get(*id))
            .any(|el| matches!(el.kind, ElementKind::Rect { .. }));
        let has_connector = self
            .selected
            .iter()
            .filter_map(|id| self.doc.get(*id))
            .any(|el| matches!(el.kind, ElementKind::Connector { .. }));

        let selected_note_card_path = if self.selected.len() == 1 {
            self.selected
                .first()
                .and_then(|id| self.doc.get(*id))
                .and_then(|el| match &el.kind {
                    ElementKind::NoteCard { note_path, .. } => {
                        self.resolve_note_card_path(note_path)
                    }
                    _ => None,
                })
        } else {
            None
        };

        let can_group = self.selected.len() >= 2;
        let is_grouped = self.selection_has_group();
        let est_w = 370.0_f32
            + if has_fillable { 64.0 } else { 0.0 }
            + if has_rect { 44.0 } else { 0.0 }
            + if has_connector { 92.0 } else { 0.0 }
            + if can_group || is_grouped { 32.0 } else { 0.0 }
            + if selected_note_card_path.is_some() {
                80.0
            } else {
                0.0
            };
        let bar_h = 34.0_f32;

        let center_x = (tl_x + br_x) * 0.5;
        let left = (center_x - est_w * 0.5).clamp(14.0, (vw - est_w - 14.0).max(14.0));
        let above_y = tl_y - SELECTION_PAD_PX - bar_h - 10.0;
        let below_y = br_y + SELECTION_PAD_PX + 10.0;
        // Flip below selection when near the top edge (so it never collides with top tool pill).
        let top = if above_y < 64.0 {
            below_y.clamp(64.0, (vh - bar_h - 56.0).max(64.0))
        } else {
            above_y.clamp(64.0, (vh - bar_h - 56.0).max(64.0))
        };

        let dark = cx.theme().is_dark();
        let border = cx.theme().border;
        let primary = cx.theme().primary;

        let color_dots =
            h_flex()
                .gap_1()
                .items_center()
                .children(CanvasColor::PALETTE.iter().enumerate().map(|(i, col)| {
                    let active = self.current_style.stroke == *col;
                    let swatch = rgba_to_hsla(col.stroke_rgba(dark));
                    let col_clone = col.clone();
                    div()
                        .id(("ctx-color", i))
                        .size(px(18.0))
                        .rounded(px(9.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(active, |d| d.border_2().border_color(primary))
                        .when(!active, |d| d.border_1().border_color(border))
                        .tooltip(move |window, cx| {
                            Tooltip::new(tr(color_label_key(&CanvasColor::PALETTE[i])))
                                .build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_color(col_clone.clone(), cx);
                        }))
                        .child(div().size(px(11.0)).rounded(px(5.5)).bg(swatch))
                }));

        let bar = Self::pill_container("canvas-context-bar", cx)
            .child(color_dots)
            .when(has_fillable, |d| {
                d.child(Self::pill_divider(cx)).child(
                    Button::new("ctx-fill-cycle")
                        .ghost()
                        .xsmall()
                        .icon(IconName::PaintBucket)
                        .label(tr(fill_label_key(self.current_style.fill)))
                        .tooltip(tr("canvas_fill"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cycle_selected_fill(cx);
                        })),
                )
            })
            .child(Self::pill_divider(cx))
            .children(StrokeWidth::ALL.into_iter().enumerate().map(|(i, w)| {
                Button::new(("ctx-sw", i))
                    .ghost()
                    .xsmall()
                    .selected(self.current_style.stroke_width == w)
                    .label(tr(width_label_key(w)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_stroke_width(w, cx);
                    }))
            }))
            .when(has_rect, |d| {
                d.child(Self::pill_divider(cx)).child(
                    Button::new("ctx-radius-cycle")
                        .ghost()
                        .xsmall()
                        .label(format!("R{}", self.current_radius.px() as i32))
                        .tooltip(tr("canvas_radius"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cycle_selected_radius(cx);
                        })),
                )
            })
            .when(has_connector, |d| {
                d.child(Self::pill_divider(cx))
                    .child(
                        Button::new("ctx-arrow-start")
                            .ghost()
                            .xsmall()
                            .label(format!("←{}", tr(arrow_label_key(self.current_start_head))))
                            .tooltip(tr("canvas_arrow_start"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cycle_start_head(cx);
                            })),
                    )
                    .child(
                        Button::new("ctx-arrow-end")
                            .ghost()
                            .xsmall()
                            .label(format!("{}→", tr(arrow_label_key(self.current_end_head))))
                            .tooltip(tr("canvas_arrow_end"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cycle_end_head(cx);
                            })),
                    )
            })
            .when_some(selected_note_card_path, |d, note_abs| {
                d.child(Self::pill_divider(cx)).child(
                    Button::new("ctx-open-note-card")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ExternalLink)
                        .label(tr("canvas_open_note"))
                        .on_click(cx.listener(move |_this, _, _, cx| {
                            cx.emit(CanvasEvent::OpenNote(note_abs.clone()));
                        })),
                )
            })
            .child(Self::pill_divider(cx))
            .when(can_group || is_grouped, |d| {
                d.child(
                    Button::new("ctx-group")
                        .ghost()
                        .xsmall()
                        .icon(if is_grouped {
                            IconName::Ungroup
                        } else {
                            IconName::Group
                        })
                        .tooltip(tr(if is_grouped {
                            "canvas_ungroup"
                        } else {
                            "canvas_group"
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if is_grouped {
                                this.ungroup_selected(cx);
                            } else {
                                this.group_selected(cx);
                            }
                        })),
                )
            })
            .child(
                Button::new("ctx-duplicate")
                    .ghost()
                    .xsmall()
                    .icon(IconName::CopyPlus)
                    .tooltip(tr("canvas_duplicate"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.duplicate_selected(cx);
                    })),
            )
            .child(
                Button::new("ctx-bring-front")
                    .ghost()
                    .xsmall()
                    .icon(IconName::BringToFront)
                    .tooltip(tr("canvas_bring_front"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.bring_selected_to_front(cx);
                    })),
            )
            .child(
                Button::new("ctx-send-back")
                    .ghost()
                    .xsmall()
                    .icon(IconName::SendToBack)
                    .tooltip(tr("canvas_send_back"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.send_selected_to_back(cx);
                    })),
            )
            .child(
                Button::new("ctx-delete")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Trash)
                    .tooltip(tr("canvas_delete"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.delete_selected(cx);
                    })),
            );

        Some(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .child(bar)
                .into_any_element(),
        )
    }

    /// Right-click context menu anchored at the pointer for changing the style of selected shape(s).
    pub(crate) fn render_shape_context_menu(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let pos = self.context_menu_pos?;
        if self.selected.is_empty() || self.confirm_close {
            return None;
        }
        let bounds = self.canvas_bounds.get()?;
        let vw = f32::from(bounds.size.width);
        let vh = f32::from(bounds.size.height);

        let has_fillable = self
            .selected
            .iter()
            .filter_map(|id| self.doc.get(*id))
            .any(|el| el.kind.is_fillable());
        let has_rect = self
            .selected
            .iter()
            .filter_map(|id| self.doc.get(*id))
            .any(|el| matches!(el.kind, ElementKind::Rect { .. }));
        let has_connector = self
            .selected
            .iter()
            .filter_map(|id| self.doc.get(*id))
            .any(|el| matches!(el.kind, ElementKind::Connector { .. }));

        let menu_w = 286.0_f32;
        let est_h = 186.0_f32
            + if has_fillable { 94.0 } else { 0.0 }
            + if has_rect { 46.0 } else { 0.0 }
            + if has_connector { 88.0 } else { 0.0 };
        let left = f32::from(pos.x).clamp(8.0, (vw - menu_w - 8.0).max(8.0));
        let top = if f32::from(pos.y) + est_h + 12.0 <= vh {
            f32::from(pos.y).max(8.0)
        } else {
            (f32::from(pos.y) - est_h).clamp(8.0, (vh - est_h - 8.0).max(8.0))
        };

        let t = cx.theme();
        let dark = t.is_dark();
        let muted = t.muted_foreground;
        let border = t.border;
        let accent_bg = t.sidebar_accent;
        let hover_bg = t.list_hover;
        let can_group = self.selected.len() >= 2;
        let is_grouped = self.selection_has_group();

        let section_title = |key: &'static str| div().text_xs().text_color(muted).child(tr(key));

        let colors_row = h_flex().gap_1p5().items_center().children(
            CanvasColor::PALETTE.iter().enumerate().map(|(i, col)| {
                let is_active = self.current_style.stroke == *col;
                let swatch = rgba_to_hsla(col.stroke_rgba(dark));
                let col_clone = col.clone();
                div()
                    .id(("ctx-menu-color", i))
                    .size(px(22.0))
                    .rounded(px(11.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(is_active, |d| d.border_2().border_color(t.primary))
                    .when(!is_active, |d| d.border_1().border_color(border))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_color(col_clone.clone(), cx);
                    }))
                    .tooltip(move |window, cx| {
                        Tooltip::new(tr(color_label_key(&CanvasColor::PALETTE[i])))
                            .build(window, cx)
                    })
                    .child(div().size(px(14.0)).rounded(px(7.0)).bg(swatch))
            }),
        );

        let fills_grid =
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(FillStyle::ALL.into_iter().enumerate().map(|(i, fill)| {
                    let active = self.current_style.fill == fill;
                    div()
                        .id(("ctx-menu-fill", i))
                        .px_2()
                        .py_0p5()
                        .rounded(px(6.0))
                        .text_xs()
                        .cursor_pointer()
                        .border_1()
                        .border_color(if active { t.primary } else { border })
                        .when(active, |d| d.bg(accent_bg))
                        .when(!active, |d| d.hover(move |d| d.bg(hover_bg)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_fill(fill, cx);
                        }))
                        .child(tr(fill_label_key(fill)))
                }));

        let radius_row = h_flex()
            .gap_1()
            .children(CornerRadius::ALL.into_iter().enumerate().map(|(i, r)| {
                let active = self.current_radius == r;
                Button::new(("ctx-menu-radius", i))
                    .ghost()
                    .xsmall()
                    .selected(active)
                    .label(tr(radius_label_key(r)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_corner_radius(r, cx);
                    }))
            }));

        let stroke_row = h_flex()
            .gap_1()
            .items_center()
            .children(StrokeWidth::ALL.into_iter().enumerate().map(|(i, w)| {
                let active = self.current_style.stroke_width == w;
                Button::new(("ctx-menu-width", i))
                    .ghost()
                    .xsmall()
                    .selected(active)
                    .label(tr(width_label_key(w)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_stroke_width(w, cx);
                    }))
            }))
            .child(div().w(px(1.0)).h(px(16.0)).mx_1().bg(border))
            .child(
                Button::new("ctx-menu-solid")
                    .ghost()
                    .xsmall()
                    .selected(self.current_style.stroke_style == StrokeStyle::Solid)
                    .label(tr("canvas_stroke_solid"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.apply_stroke_style(StrokeStyle::Solid, cx);
                    })),
            )
            .child(
                Button::new("ctx-menu-dashed")
                    .ghost()
                    .xsmall()
                    .selected(self.current_style.stroke_style == StrokeStyle::Dashed)
                    .label(tr("canvas_stroke_dashed"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.apply_stroke_style(StrokeStyle::Dashed, cx);
                    })),
            );

        let start_arrows = h_flex()
            .gap_1()
            .children(ArrowHead::ALL.into_iter().enumerate().map(|(i, head)| {
                Button::new(("ctx-menu-start-arrow", i))
                    .ghost()
                    .xsmall()
                    .selected(self.current_start_head == head)
                    .label(tr(arrow_label_key(head)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_start_head(head, cx);
                    }))
            }));

        let end_arrows = h_flex()
            .gap_1()
            .children(ArrowHead::ALL.into_iter().enumerate().map(|(i, head)| {
                Button::new(("ctx-menu-end-arrow", i))
                    .ghost()
                    .xsmall()
                    .selected(self.current_end_head == head)
                    .label(tr(arrow_label_key(head)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_end_head(head, cx);
                    }))
            }));

        let opacity_row =
            h_flex()
                .gap_1()
                .children(
                    [0.25_f32, 0.50, 0.75, 1.00]
                        .into_iter()
                        .enumerate()
                        .map(|(i, op)| {
                            let active = (self.current_style.opacity - op).abs() < 0.05;
                            Button::new(("ctx-menu-opacity", i))
                                .ghost()
                                .xsmall()
                                .selected(active)
                                .label(format!("{}%", (op * 100.0) as u32))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.apply_opacity(op, cx);
                                }))
                        }),
                );

        let actions_row = h_flex()
            .gap_0p5()
            .items_center()
            .child(
                Button::new("ctx-menu-group")
                    .ghost()
                    .xsmall()
                    .icon(if is_grouped {
                        IconName::Ungroup
                    } else {
                        IconName::Group
                    })
                    .tooltip(tr(if is_grouped {
                        "canvas_ungroup"
                    } else {
                        "canvas_group"
                    }))
                    .disabled(!is_grouped && !can_group)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_grouped {
                            this.ungroup_selected(cx);
                        } else {
                            this.group_selected(cx);
                        }
                    })),
            )
            .child(
                Button::new("ctx-menu-duplicate")
                    .ghost()
                    .xsmall()
                    .icon(IconName::CopyPlus)
                    .tooltip(tr("canvas_duplicate"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu_pos = None;
                        this.duplicate_selected(cx);
                    })),
            )
            .child(Self::pill_divider(cx))
            .child(
                Button::new("ctx-menu-bring-front")
                    .ghost()
                    .xsmall()
                    .icon(IconName::BringToFront)
                    .tooltip(tr("canvas_bring_front"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.bring_selected_to_front(cx);
                    })),
            )
            .child(
                Button::new("ctx-menu-send-back")
                    .ghost()
                    .xsmall()
                    .icon(IconName::SendToBack)
                    .tooltip(tr("canvas_send_back"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.send_selected_to_back(cx);
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("ctx-menu-delete")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Trash)
                    .tooltip(tr("canvas_delete"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.delete_selected(cx);
                    })),
            );

        let menu = popover::surface(
            v_flex()
                .id("canvas-shape-context-menu")
                .w(px(menu_w))
                .p_3()
                .gap_2p5()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation()),
            cx,
        )
        .child(
            v_flex()
                .gap_1()
                .child(section_title("canvas_color"))
                .child(colors_row),
        )
        .when(has_fillable, |d| {
            d.child(
                v_flex()
                    .gap_1()
                    .child(section_title("canvas_fill"))
                    .child(fills_grid),
            )
        })
        .when(has_rect, |d| {
            d.child(
                v_flex()
                    .gap_1()
                    .child(section_title("canvas_corner_radius"))
                    .child(radius_row),
            )
        })
        .child(
            v_flex()
                .gap_1()
                .child(section_title("canvas_stroke"))
                .child(stroke_row),
        )
        .when(has_connector, |d| {
            d.child(
                v_flex()
                    .gap_1()
                    .child(section_title("canvas_arrow_start"))
                    .child(start_arrows),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(section_title("canvas_arrow_end"))
                    .child(end_arrows),
            )
        })
        .child(
            v_flex()
                .gap_1()
                .child(section_title("canvas_opacity"))
                .child(opacity_row),
        )
        .child(div().h(px(1.0)).w_full().bg(border))
        .child(actions_row);

        Some(div().absolute().left(px(left)).top(px(top)).child(menu))
    }

    /// In-view confirmation dialog shown when attempting to close a dirty canvas.
    pub(crate) fn render_confirm_close(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let muted = t.muted_foreground;
        let dark = t.is_dark();

        div()
            .id("canvas-confirm-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(if dark { 0.45 } else { 0.25 }))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                popover::dialog_surface(
                    v_flex()
                        .id("canvas-confirm-dialog")
                        .w(px(360.0))
                        .p_5()
                        .gap_3(),
                    cx,
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(Icon::new(IconName::Save).small())
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .child(tr("canvas_unsaved_title")),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(tr("canvas_unsaved_body")),
                )
                .child(
                    h_flex()
                        .mt_1()
                        .gap_2()
                        .justify_end()
                        .child(
                            Button::new("canvas-confirm-cancel")
                                .ghost()
                                .small()
                                .label(tr("canvas_cancel"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_close = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("canvas-confirm-discard")
                                .danger()
                                .ghost()
                                .small()
                                .label(tr("canvas_discard"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_close = false;
                                    cx.emit(CanvasEvent::Closed);
                                })),
                        )
                        .child(
                            Button::new("canvas-confirm-save")
                                .primary()
                                .small()
                                .label(tr("canvas_save"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_save(cx);
                                })),
                        ),
                ),
            )
    }
}
