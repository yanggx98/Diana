//! Interactive Local / Global note link graph overlay painted natively with GPUI.

use std::{cell::Cell, path::PathBuf, rc::Rc};

use diana_core::{
    Note,
    graph::{GraphMode, GraphOptions, LinkGraph},
    link::BacklinkIndex,
};
use gpui::{
    BorderStyle, Bounds, Context, Corners, Edges, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, PathBuilder, Pixels, Point, Render,
    ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _,
    TextAlign, TextRun, Window, canvas, div, fill, hsla, point, px, quad, size,
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Icon, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex, v_flex,
    },
    prelude::FluentBuilder as _,
};

use crate::i18n::{message, tr};

/// Events emitted by [`GraphView`] to the hosting workspace.
#[derive(Clone, Debug)]
pub enum GraphEvent {
    OpenNote(PathBuf),
    Close,
}

#[derive(Clone, Copy)]
enum DragKind {
    Pan {
        start: Point<Pixels>,
        pan: (f32, f32),
    },
    Node {
        id: usize,
    },
}

/// Interactive note relationship graph modal view.
pub struct GraphView {
    graph: LinkGraph,
    options: GraphOptions,
    index: BacklinkIndex,
    notes: Vec<Note>,
    current_note: Option<PathBuf>,
    pan: (f32, f32),
    zoom: f32,
    hovered: Option<usize>,
    selected: Option<usize>,
    drag: Option<DragKind>,
    canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    focus: FocusHandle,
}

impl EventEmitter<GraphEvent> for GraphView {}

impl Focusable for GraphView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl GraphView {
    pub fn new(
        index: BacklinkIndex,
        notes: Vec<Note>,
        current_note: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mode = match &current_note {
            Some(center) => GraphMode::Local {
                center: center.clone(),
                depth: 1,
            },
            None => GraphMode::Global,
        };
        let options = GraphOptions {
            mode,
            show_orphans: true,
            show_broken: true,
            filter: String::new(),
        };
        let graph = LinkGraph::build(&index, &notes, &options);
        Self {
            graph,
            options,
            index,
            notes,
            current_note,
            pan: (0.0, 0.0),
            zoom: 1.0,
            hovered: None,
            selected: None,
            drag: None,
            canvas_bounds: Rc::new(Cell::new(None)),
            focus: cx.focus_handle(),
        }
    }

    fn rebuild(&mut self, reset_view: bool, cx: &mut Context<Self>) {
        self.graph = LinkGraph::build(&self.index, &self.notes, &self.options);
        self.hovered = None;
        self.selected = None;
        self.drag = None;
        if reset_view {
            self.pan = (0.0, 0.0);
            self.zoom = 1.0;
        }
        cx.notify();
    }

    fn node_radius(degree: usize, is_center: bool, zoom: f32) -> f32 {
        let base = if is_center {
            8.5
        } else {
            (5.0 + (degree as f32).sqrt() * 2.2).clamp(5.0, 13.0)
        };
        base * zoom.sqrt().clamp(0.7, 1.45)
    }

    fn graph_to_screen(&self, bounds: Bounds<Pixels>, x: f32, y: f32) -> Point<Pixels> {
        point(
            bounds.origin.x + bounds.size.width * 0.5 + px(self.pan.0 + x * self.zoom),
            bounds.origin.y + bounds.size.height * 0.5 + px(self.pan.1 + y * self.zoom),
        )
    }

    fn screen_to_graph(&self, bounds: Bounds<Pixels>, pos: Point<Pixels>) -> (f32, f32) {
        let gx =
            (f32::from(pos.x - bounds.origin.x) - f32::from(bounds.size.width) * 0.5 - self.pan.0)
                / self.zoom;
        let gy =
            (f32::from(pos.y - bounds.origin.y) - f32::from(bounds.size.height) * 0.5 - self.pan.1)
                / self.zoom;
        (gx, gy)
    }

    fn hit_node(&self, pos: Point<Pixels>) -> Option<usize> {
        let bounds = self.canvas_bounds.get()?;
        if !bounds.contains(&pos) {
            return None;
        }
        let mut best: Option<(usize, f32)> = None;
        for node in &self.graph.nodes {
            let p = self.graph_to_screen(bounds, node.x, node.y);
            let r = Self::node_radius(node.degree(), node.is_center, self.zoom) + 5.0;
            let dx = f32::from(pos.x - p.x);
            let dy = f32::from(pos.y - p.y);
            let d2 = dx * dx + dy * dy;
            if d2 <= r * r && best.is_none_or(|(_, bd)| d2 < bd) {
                best = Some((node.id, d2));
            }
        }
        best.map(|(id, _)| id)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        if let Some(id) = self.hit_node(event.position) {
            self.selected = Some(id);
            if event.click_count >= 2 {
                if let Some(node) = self.graph.nodes.get(id)
                    && node.exists
                {
                    cx.emit(GraphEvent::OpenNote(node.path.clone()));
                }
                return;
            }
            self.drag = Some(DragKind::Node { id });
            cx.notify();
            return;
        }
        self.selected = None;
        self.drag = Some(DragKind::Pan {
            start: event.position,
            pan: self.pan,
        });
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        match self.drag {
            Some(DragKind::Pan { start, pan }) => {
                self.pan = (
                    pan.0 + f32::from(event.position.x - start.x),
                    pan.1 + f32::from(event.position.y - start.y),
                );
                cx.notify();
            }
            Some(DragKind::Node { id }) => {
                if let Some(bounds) = self.canvas_bounds.get() {
                    let (gx, gy) = self.screen_to_graph(bounds, event.position);
                    if let Some(node) = self.graph.nodes.get_mut(id) {
                        node.x = gx;
                        node.y = gy;
                    }
                    cx.notify();
                }
            }
            None => {
                let next = self.hit_node(event.position);
                if next != self.hovered {
                    self.hovered = next;
                    cx.notify();
                }
            }
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    fn on_scroll_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let dy = match event.delta {
            ScrollDelta::Lines(p) => p.y * 24.0,
            ScrollDelta::Pixels(p) => f32::from(p.y),
        };
        if dy.abs() < 0.01 {
            return;
        }
        let factor = if dy > 0.0 { 1.1 } else { 1.0 / 1.1 };
        let old_zoom = self.zoom;
        let new_zoom = (old_zoom * factor).clamp(0.25, 3.0);
        if (new_zoom - old_zoom).abs() < 0.001 {
            return;
        }
        // Keep the point under the cursor stationary while zooming.
        if let Some(bounds) = self.canvas_bounds.get() {
            let cx_off =
                f32::from(event.position.x - bounds.origin.x) - f32::from(bounds.size.width) * 0.5;
            let cy_off =
                f32::from(event.position.y - bounds.origin.y) - f32::from(bounds.size.height) * 0.5;
            let ratio = new_zoom / old_zoom;
            self.pan.0 = cx_off - (cx_off - self.pan.0) * ratio;
            self.pan.1 = cy_off - (cy_off - self.pan.1) * ratio;
        }
        self.zoom = new_zoom;
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.emit(GraphEvent::Close);
        }
    }
}

impl Render for GraphView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (bg, border, fg, muted, primary, danger, hover_bg, radius) = (
            t.background,
            t.border,
            t.foreground,
            t.muted_foreground,
            t.primary,
            t.danger,
            t.list_hover,
            t.radius,
        );

        let is_local_1 = matches!(self.options.mode, GraphMode::Local { depth: 1, .. });
        let is_local_2 = matches!(self.options.mode, GraphMode::Local { depth: 2, .. });
        let is_global = matches!(self.options.mode, GraphMode::Global);
        let has_current = self.current_note.is_some();

        // Snapshot data for canvas painting.
        let graph = self.graph.clone();
        let pan = self.pan;
        let zoom = self.zoom;
        let active_node = self.hovered.or(self.selected);
        let active_neighbors = active_node.map(|id| graph.neighbors(id));
        let bounds_cell = self.canvas_bounds.clone();

        let graph_canvas = canvas(
            move |bounds, _, _| {
                bounds_cell.set(Some(bounds));
                bounds
            },
            move |bounds, _, window, cx| {
                let to_screen = |x: f32, y: f32| {
                    point(
                        bounds.origin.x + bounds.size.width * 0.5 + px(pan.0 + x * zoom),
                        bounds.origin.y + bounds.size.height * 0.5 + px(pan.1 + y * zoom),
                    )
                };

                // 1. Paint edges with subtle directional arrowheads.
                for edge in &graph.edges {
                    let (Some(a), Some(b)) = (graph.nodes.get(edge.from), graph.nodes.get(edge.to))
                    else {
                        continue;
                    };
                    let p0 = to_screen(a.x, a.y);
                    let p1 = to_screen(b.x, b.y);
                    let highlighted =
                        active_node.is_some_and(|id| id == edge.from || id == edge.to);
                    let edge_color = if highlighted {
                        primary.opacity(0.85)
                    } else if active_node.is_some() {
                        border.opacity(0.22)
                    } else {
                        muted.opacity(0.38)
                    };
                    let mut pb = PathBuilder::stroke(px(if highlighted { 1.6 } else { 1.1 }));
                    pb.move_to(p0);
                    pb.line_to(p1);
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, edge_color);
                    }
                    // Directional arrowhead near target node edge.
                    let dx = f32::from(p1.x - p0.x);
                    let dy = f32::from(p1.y - p0.y);
                    let len = (dx * dx + dy * dy).sqrt();
                    let target_r = Self::node_radius(b.degree(), b.is_center, zoom);
                    if len > target_r + 12.0 {
                        let ux = dx / len;
                        let uy = dy / len;
                        let tip = point(
                            p1.x - px(ux * (target_r + 2.0)),
                            p1.y - px(uy * (target_r + 2.0)),
                        );
                        let arrow_len = 6.0_f32;
                        let arrow_w = 3.2_f32;
                        let left = point(
                            tip.x - px(ux * arrow_len - uy * arrow_w),
                            tip.y - px(uy * arrow_len + ux * arrow_w),
                        );
                        let right = point(
                            tip.x - px(ux * arrow_len + uy * arrow_w),
                            tip.y - px(uy * arrow_len - ux * arrow_w),
                        );
                        let mut ap = PathBuilder::fill();
                        ap.move_to(tip);
                        ap.line_to(left);
                        ap.line_to(right);
                        ap.close();
                        if let Ok(path) = ap.build() {
                            window.paint_path(path, edge_color);
                        }
                    }
                }

                // 2. Paint nodes.
                let show_all_labels = graph.nodes.len() <= 36 || zoom >= 0.85;
                let style = window.text_style();
                let font_size = px(11.0);
                let line_height = px(14.0);

                for node in &graph.nodes {
                    let center = to_screen(node.x, node.y);
                    let r = Self::node_radius(node.degree(), node.is_center, zoom);
                    let is_active = active_node == Some(node.id);
                    let is_neighbor = active_neighbors
                        .as_ref()
                        .is_some_and(|set| set.contains(&node.id));
                    let dimmed = active_node.is_some() && !is_active && !is_neighbor;

                    let node_rect = Bounds::new(
                        point(center.x - px(r), center.y - px(r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    );
                    if is_active || node.is_center {
                        let ring_r = r + 3.5;
                        let ring_rect = Bounds::new(
                            point(center.x - px(ring_r), center.y - px(ring_r)),
                            size(px(ring_r * 2.0), px(ring_r * 2.0)),
                        );
                        window.paint_quad(fill(
                            ring_rect,
                            primary.opacity(if is_active { 0.22 } else { 0.14 }),
                        ));
                    }
                    if !node.exists {
                        let stroke = danger.opacity(if dimmed { 0.25 } else { 0.85 });
                        window.paint_quad(quad(
                            node_rect,
                            Corners::all(px(r)),
                            bg,
                            Edges::all(px(1.5)),
                            stroke,
                            BorderStyle::Solid,
                        ));
                    } else {
                        let fill_color = if is_active || node.is_center {
                            primary
                        } else if is_neighbor {
                            primary.opacity(0.75)
                        } else if dimmed {
                            muted.opacity(0.22)
                        } else {
                            fg.opacity(0.72)
                        };
                        let mut circle = fill(node_rect, fill_color);
                        circle.corner_radii = Corners::all(px(r));
                        window.paint_quad(circle);
                    }

                    // 3. Paint node title label.
                    if show_all_labels || is_active || is_neighbor || node.is_center {
                        let label_color = if is_active || node.is_center {
                            fg
                        } else if !node.exists {
                            danger.opacity(if dimmed { 0.2 } else { 0.85 })
                        } else if dimmed {
                            muted.opacity(0.18)
                        } else {
                            muted
                        };
                        let label: SharedString = node.title.clone().into();
                        let run = TextRun {
                            len: label.len(),
                            font: style.font(),
                            color: label_color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let shaped =
                            window
                                .text_system()
                                .shape_line(label, font_size, &[run], None);
                        let label_x = center.x - shaped.width() * 0.5;
                        let label_y = center.y + px(r + 4.0);
                        shaped
                            .paint(
                                point(label_x, label_y),
                                line_height,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            )
                            .ok();
                    }
                }
            },
        )
        .size_full();

        let inspected = active_node.and_then(|id| self.graph.nodes.get(id)).cloned();
        let node_count = self.graph.nodes.len();
        let edge_count = self.graph.edges.len();

        let tab_btn = |id: &'static str, label: &'static str, active: bool, enabled: bool| {
            div()
                .id(id)
                .px_2p5()
                .py_1()
                .rounded(radius)
                .text_xs()
                .when(active, |d| d.bg(hover_bg).text_color(fg))
                .when(!active && enabled, |d| {
                    d.text_color(muted)
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                })
                .when(!enabled, |d| d.text_color(muted.opacity(0.4)))
                .child(tr(label))
        };

        div()
            .id("graph-backdrop")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .absolute()
            .inset_0()
            .bg(hsla(0.0, 0.0, 0.0, 0.45))
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| {
                    cx.emit(GraphEvent::Close);
                }),
            )
            .child(
                v_flex()
                    .id("graph-modal")
                    .w_full()
                    .h_full()
                    .max_w(px(1080.0))
                    .max_h(px(740.0))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .rounded(px(10.0))
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Header toolbar
                    .child(
                        h_flex()
                            .h(px(44.0))
                            .px_3()
                            .gap_2()
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(border)
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(
                                        tab_btn(
                                            "graph-local-1",
                                            "graph_local_1",
                                            is_local_1,
                                            has_current,
                                        )
                                        .when(
                                            has_current,
                                            |d| {
                                                d.on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(center) = this.current_note.clone()
                                                    {
                                                        this.options.mode =
                                                            GraphMode::Local { center, depth: 1 };
                                                        this.rebuild(true, cx);
                                                    }
                                                }))
                                            },
                                        ),
                                    )
                                    .child(
                                        tab_btn(
                                            "graph-local-2",
                                            "graph_local_2",
                                            is_local_2,
                                            has_current,
                                        )
                                        .when(
                                            has_current,
                                            |d| {
                                                d.on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(center) = this.current_note.clone()
                                                    {
                                                        this.options.mode =
                                                            GraphMode::Local { center, depth: 2 };
                                                        this.rebuild(true, cx);
                                                    }
                                                }))
                                            },
                                        ),
                                    )
                                    .child(
                                        tab_btn("graph-global", "graph_global", is_global, true)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.options.mode = GraphMode::Global;
                                                this.rebuild(true, cx);
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .when(is_global, |d| {
                                        d.child(
                                            tab_btn(
                                                "graph-toggle-orphans",
                                                "graph_orphans",
                                                self.options.show_orphans,
                                                true,
                                            )
                                            .on_click(
                                                cx.listener(|this, _, _, cx| {
                                                    this.options.show_orphans =
                                                        !this.options.show_orphans;
                                                    this.rebuild(false, cx);
                                                }),
                                            ),
                                        )
                                    })
                                    .child(
                                        tab_btn(
                                            "graph-toggle-broken",
                                            "graph_broken",
                                            self.options.show_broken,
                                            true,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.options.show_broken =
                                                    !this.options.show_broken;
                                                this.rebuild(false, cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        Button::new("graph-reset")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::RotateCcw)
                                            .tooltip(tr("graph_reset"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.pan = (0.0, 0.0);
                                                this.zoom = 1.0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("graph-close")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Close)
                                            .on_click(cx.listener(|_, _, _, cx| {
                                                cx.emit(GraphEvent::Close);
                                            })),
                                    ),
                            ),
                    )
                    // Interactive canvas area
                    .child(
                        div()
                            .id("graph-canvas-wrap")
                            .flex_1()
                            .relative()
                            .overflow_hidden()
                            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                            .on_mouse_move(cx.listener(|this, e, _, cx| this.on_mouse_move(e, cx)))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, e, _, cx| this.on_mouse_up(e, cx)),
                            )
                            .on_scroll(cx.listener(|this, e, _, cx| this.on_scroll_wheel(e, cx)))
                            .child(graph_canvas)
                            .when(node_count == 0, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_sm()
                                        .text_color(muted)
                                        .child(tr("graph_empty")),
                                )
                            }),
                    )
                    // Bottom status / node inspector bar
                    .child(
                        h_flex()
                            .h(px(36.0))
                            .px_3()
                            .gap_3()
                            .items_center()
                            .justify_between()
                            .border_t_1()
                            .border_color(border)
                            .text_xs()
                            .text_color(muted)
                            .child(match inspected {
                                Some(node) => {
                                    let info = message(
                                        "graph_node_stats",
                                        &[
                                            ("in", &node.in_degree.to_string()),
                                            ("out", &node.out_degree.to_string()),
                                        ],
                                    );
                                    let open_path = node.exists.then_some(node.path.clone());
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            Icon::new(IconName::FileText)
                                                .xsmall()
                                                .text_color(if node.exists { fg } else { danger }),
                                        )
                                        .child(
                                            div()
                                                .text_color(if node.exists { fg } else { danger })
                                                .child(node.title),
                                        )
                                        .child(div().text_color(muted).child(info))
                                        .when_some(open_path, |d, path| {
                                            d.child(
                                                Button::new("graph-open-note")
                                                    .ghost()
                                                    .xsmall()
                                                    .label(tr("graph_open_note"))
                                                    .on_click(cx.listener(move |_, _, _, cx| {
                                                        cx.emit(GraphEvent::OpenNote(path.clone()));
                                                    })),
                                            )
                                        })
                                        .into_any_element()
                                }
                                None => div()
                                    .child(message(
                                        "graph_summary",
                                        &[
                                            ("nodes", &node_count.to_string()),
                                            ("edges", &edge_count.to_string()),
                                        ],
                                    ))
                                    .into_any_element(),
                            })
                            .child(div().text_color(muted).child(tr("graph_hint"))),
                    ),
            )
    }
}
