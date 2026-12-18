//! Block controls share their painted rectangles with mouse input and tooltips.

use gpui::{
    AnyElement, App, AppContext, BorderStyle, Bounds, Corners, Edges, InteractiveElement,
    IntoElement, ParentElement, PathBuilder, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, fill, hsla, point, px, quad, size,
};

use super::{
    Editor,
    layout::{CardAction, DiagramView, EditorLayout},
    style::{BlockMetrics, Palette},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Copy(usize),
    Diagram(usize, DiagramView),
    CalloutFold(usize),
    CalloutIcon(usize),
    Card(usize, CardAction),
    EditDrawing(usize),
}

#[derive(Clone, Copy)]
pub(super) struct Button {
    pub action: Action,
    pub bounds: Bounds<Pixels>,
    hit_bounds: Bounds<Pixels>,
    selected: bool,
    label: &'static str,
}

impl Button {
    fn new(
        action: Action,
        local: Bounds<Pixels>,
        origin: Point<Pixels>,
        label: &'static str,
    ) -> Self {
        let bounds = Bounds::new(origin + local.origin, local.size);
        Self {
            action,
            bounds,
            hit_bounds: bounds,
            selected: false,
            label,
        }
    }

    pub fn hit(buttons: &[Self], at: Point<Pixels>) -> Option<Action> {
        buttons
            .iter()
            .rev()
            .find(|button| button.hit_bounds.contains(&at))
            .map(|button| button.action)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct HoveredBlocks {
    code: Option<usize>,
    diagram: Option<usize>,
    card: Option<usize>,
    image: Option<usize>,
}

impl HoveredBlocks {
    pub fn at(layout: &EditorLayout, bounds: Bounds<Pixels>, at: Point<Pixels>) -> Self {
        let local = at - bounds.origin;
        let width = bounds.size.width;
        Self {
            code: layout.code_box_at(local, width).map(|block| block.first),
            diagram: layout.diagram_box_at(local).map(|block| block.start),
            card: layout.card_box_at(local).map(|block| block.start),
            image: layout.image_at(local),
        }
    }
}

#[derive(Default)]
pub(super) struct Controls {
    pub buttons: Vec<Button>,
    pub hovered: Option<Action>,
    pub hovered_blocks: HoveredBlocks,
    pub clip: Option<Bounds<Pixels>>,
    pressed: Option<Action>,
    tracks: Vec<Bounds<Pixels>>,
    input: Option<AnyElement>,
}

impl Controls {
    pub fn new(
        editor: &Editor,
        layout: &EditorLayout,
        bounds: Bounds<Pixels>,
        metrics: BlockMetrics,
        window: &Window,
    ) -> Self {
        if editor.block_drag.is_some() {
            return Self::default();
        }
        let clip = bounds.intersect(&window.content_mask().bounds);
        let mouse = window.mouse_position();
        let pointer_inside = clip.contains(&mouse);
        let hovered_blocks = if pointer_inside {
            HoveredBlocks::at(layout, bounds, mouse)
        } else {
            HoveredBlocks::default()
        };
        let mut controls = Self {
            pressed: editor.pressed_control,
            hovered_blocks,
            clip: Some(clip),
            ..Self::default()
        };
        let width = bounds.size.width;
        for code in &layout.code_boxes {
            let copied = editor
                .copied_code
                .is_some_and(|(line, _)| line == code.first);
            let diagram = layout.lines[code.first]
                .diagram_block
                .map(|(start, _)| start);
            if (copied
                || hovered_blocks.code == Some(code.first)
                || diagram.is_some_and(|start| hovered_blocks.diagram == Some(start)))
                && layout.lines[code.first..=code.last].iter().any(|line| {
                    line.display.as_ref().is_some_and(|display| {
                        display.block.code == diana_core::display::CodeLine::Content
                    })
                })
            {
                let mut button = Button::new(
                    Action::Copy(code.first),
                    layout.copy_button_bounds(code, width),
                    bounds.origin,
                    if copied {
                        "block_copied"
                    } else {
                        "block_copy_code"
                    },
                );
                button.selected = copied;
                controls.buttons.push(button);
            }
        }
        for callout in &layout.callout_boxes {
            if bounds.origin.y + callout.header_bottom < clip.top()
                || bounds.origin.y + callout.top > clip.bottom()
            {
                continue;
            }
            controls.buttons.push(Button::new(
                Action::CalloutIcon(callout.start),
                callout.icon_button(&metrics),
                bounds.origin,
                "callout_change_icon",
            ));
            if let Some(fold) = callout.fold_button(width) {
                controls.buttons.push(Button::new(
                    Action::CalloutFold(callout.start),
                    fold,
                    bounds.origin,
                    if callout.folded {
                        "block_expand"
                    } else {
                        "block_collapse"
                    },
                ));
            }
        }
        for diagram in &layout.diagram_boxes {
            if hovered_blocks.diagram == Some(diagram.start)
                || diagram.mode != DiagramView::Rendered
            {
                let bar = diagram.switcher_bounds(width);
                let track = Bounds::new(bounds.origin + bar.origin, bar.size);
                if !track.intersects(&clip) {
                    continue;
                }
                controls.tracks.push(track);
                for (mode, rect) in diagram.segments(width) {
                    let mut button = Button::new(
                        Action::Diagram(diagram.start, mode),
                        rect,
                        bounds.origin,
                        match mode {
                            DiagramView::Source => "diagram_source",
                            DiagramView::Both => "diagram_both",
                            DiagramView::Rendered => "diagram_rendered",
                        },
                    );
                    button.selected = diagram.mode == mode;
                    controls.buttons.push(button);
                }
            }
        }
        for card in &layout.card_boxes {
            let copied = editor
                .copied_card
                .is_some_and(|(start, _)| start == card.start);
            if copied || hovered_blocks.card == Some(card.start) {
                let bar = card.action_bar_rect();
                let track = Bounds::new(bounds.origin + bar.origin, bar.size);
                if !track.intersects(&clip) {
                    continue;
                }
                controls.tracks.push(track);
                for (action, rect) in card.action_segments() {
                    let mut button = Button::new(
                        Action::Card(card.start, action),
                        rect,
                        bounds.origin,
                        match action {
                            CardAction::Edit => "card_menu_edit",
                            CardAction::Refresh => "card_menu_refresh",
                            CardAction::Copy => {
                                if copied {
                                    "block_copied"
                                } else {
                                    "card_menu_copy"
                                }
                            }
                        },
                    );
                    button.selected = action == CardAction::Copy && copied;
                    controls.buttons.push(button);
                }
            }
        }
        if let Some(line_idx) = hovered_blocks.image
            && let Some(line) = layout.lines.get(line_idx)
            && let Some(slot) = &line.image
            && editor.editable_canvas_path_for_line(line).is_some()
        {
            let btn_size = px(24.0);
            let inset = px(8.0);
            let left = line.x + px(crate::editor::image::INSET);
            let top = line.y + line.pad_top;
            let btn_x = left + (slot.width - btn_size - inset).max(px(4.0));
            let btn_y = top + inset.min((slot.height - btn_size).max(px(0.0)));
            let rect = Bounds::new(point(btn_x, btn_y), size(btn_size, btn_size));
            controls.buttons.push(Button::new(
                Action::EditDrawing(line_idx),
                rect,
                bounds.origin,
                "canvas_edit_drawing",
            ));
        }
        controls
            .buttons
            .retain(|button| button.bounds.intersects(&clip));
        for button in &mut controls.buttons {
            button.hit_bounds = button.bounds.intersect(&clip);
        }
        controls.hovered = pointer_inside
            .then(|| Button::hit(&controls.buttons, mouse))
            .flatten();
        controls
    }

    pub fn prepaint(&mut self, palette: Palette, window: &mut Window, cx: &mut App) {
        if let Some(button) = self
            .buttons
            .iter()
            .rev()
            .find(|button| Some(button.action) == self.hovered)
        {
            let target = button.hit_bounds;
            let label = SharedString::from(crate::i18n::tr(button.label));
            let block = match button.action {
                Action::Copy(block)
                | Action::Diagram(block, _)
                | Action::CalloutFold(block)
                | Action::CalloutIcon(block)
                | Action::Card(block, _)
                | Action::EditDrawing(block) => block,
            };
            let mut input = div()
                .id((button.label, block))
                .w(target.size.width)
                .h(target.size.height)
                .cursor_pointer()
                .tooltip(move |_, cx| {
                    cx.new(|_| Tooltip {
                        label: label.clone(),
                        palette,
                    })
                    .into()
                })
                .into_any_element();
            input.layout_as_root(
                size(
                    gpui::AvailableSpace::Definite(target.size.width),
                    gpui::AvailableSpace::Definite(target.size.height),
                ),
                window,
                cx,
            );
            input.prepaint_at(target.origin, window, cx);
            self.input = Some(input);
        }
    }

    pub fn paint(
        &mut self,
        palette: Palette,
        mut shift_y: impl FnMut(Pixels) -> Option<Pixels>,
        fold_chevron: Option<(usize, f32)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for track in &self.tracks {
            let Some(dy) = shift_y(track.center().y) else {
                continue;
            };
            let mut shifted = *track;
            shifted.origin.y += dy;
            paint_surface(window, shifted, palette, 0.06, true, 6.0);
        }
        for button in &self.buttons {
            let Some(dy) = shift_y(button.bounds.center().y) else {
                continue;
            };
            let mut bounds = button.bounds;
            bounds.origin.y += dy;
            let hover = self.hovered == Some(button.action);
            let pressed = hover && self.pressed == Some(button.action);
            let segmented = matches!(button.action, Action::Diagram(..) | Action::Card(..));
            let quiet = segmented
                || matches!(
                    button.action,
                    Action::CalloutIcon(_) | Action::CalloutFold(_)
                );
            if segmented && button.selected {
                // Active segment rises as a clean solid pill inside the track, clearly distinct
                // from a soft hover highlight and free of double borders.
                let active = fill(bounds, palette.block_control_background)
                    .corner_radii(Corners::all(px(4.0)));
                window.paint_quad(active);
            } else if !quiet || hover || button.selected {
                let radius = if segmented { 4.0 } else { 6.0 };
                paint_surface(
                    window,
                    bounds,
                    palette,
                    if pressed {
                        if segmented { 0.16 } else { 0.22 }
                    } else if hover {
                        if segmented { 0.09 } else { 0.14 }
                    } else if button.selected {
                        0.10
                    } else {
                        0.04
                    },
                    !segmented && !matches!(button.action, Action::CalloutIcon(_)),
                    radius,
                );
            }
            let color = if hover || button.selected {
                window.text_style().color
            } else {
                palette.marker
            };
            match button.action {
                Action::Copy(_) => {
                    paint_copy_button(window, bounds, button.selected, color, &palette)
                }
                Action::Card(_, CardAction::Edit) | Action::Diagram(_, DiagramView::Source) => {
                    paint_edit_button(window, bounds, color)
                }
                Action::Card(_, CardAction::Refresh) => paint_refresh_button(window, bounds, color),
                Action::Card(_, CardAction::Copy) => {
                    paint_copy_button(window, bounds, button.selected, color, &palette)
                }
                Action::Diagram(_, DiagramView::Both) => paint_split_button(window, bounds, color),
                Action::Diagram(_, DiagramView::Rendered) => {
                    paint_eye_button(window, bounds, color)
                }
                Action::CalloutFold(start) => {
                    let center = bounds.center();
                    let open = match fold_chevron {
                        Some((s, o)) if s == start => o,
                        _ if button.label == "block_expand" => 0.0,
                        _ => 1.0,
                    };
                    let angle = -(1.0 - open) * std::f32::consts::FRAC_PI_2;
                    let (sin, cos) = angle.sin_cos();
                    let base = [(-4.0_f32, -2.5_f32), (0.0, 2.0), (4.0, -2.5)];
                    let [left, middle, right] = base
                        .map(|(x, y)| center + point(px(x * cos - y * sin), px(x * sin + y * cos)));
                    let mut path = PathBuilder::stroke(px(1.6));
                    path.move_to(left);
                    path.line_to(middle);
                    path.line_to(right);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                }
                Action::CalloutIcon(_) => {}
                Action::EditDrawing(_) => paint_pencil_button(window, bounds, color),
            }
        }
        if let Some(input) = &mut self.input {
            input.paint(window, cx);
        }
    }
}

pub(super) struct Tooltip {
    pub(super) label: SharedString,
    pub(super) palette: Palette,
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(self.palette.code_block_border)
            .bg(self.palette.block_control_background)
            .text_color(self.palette.caret)
            .text_xs()
            .child(self.label.clone())
    }
}

fn paint_surface(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    palette: Palette,
    strength: f32,
    bordered: bool,
    radius: f32,
) {
    let bg = palette
        .block_control_background
        .blend(palette.caret.opacity(strength));
    let bg = if bordered {
        bg
    } else {
        palette.caret.opacity(strength)
    };
    let mut surface = fill(bounds, bg).corner_radii(Corners::all(px(radius)));
    if bordered {
        surface.border_widths = Edges::all(px(1.0));
        surface.border_color = palette.code_block_border;
    }
    window.paint_quad(surface);
}

fn paint_copy_button(
    window: &mut Window,
    button: Bounds<Pixels>,
    copied: bool,
    color: gpui::Hsla,
    palette: &Palette,
) {
    let unit = button.size.width / 24.0;
    // a point `x`, `y` units from the button's top left (the button is 24 units wide)
    let at = |x: f32, y: f32| point(button.origin.x + unit * x, button.origin.y + unit * y);
    if copied {
        let mut tick = PathBuilder::stroke(px(1.8));
        tick.move_to(at(6.5, 12.5));
        tick.line_to(at(10.5, 16.5));
        tick.line_to(at(17.5, 8.0));
        if let Ok(path) = tick.build() {
            window.paint_path(path, palette.checkbox);
        }
        return;
    }
    // Two sheets in the style of the Lucide "copy" icon, drawn on its 24-unit grid and centred
    // in the button at 0.6 scale: a rounded square in front and, behind it, the top left corner
    // of another one (only the edges the front one does not cover).
    let stroke = px(1.3);
    let icon = |x: f32, y: f32| at(4.8 + x * 0.6, 4.8 + y * 0.6);
    let front = Bounds::new(icon(8.0, 8.0), size(unit * 8.4, unit * 8.4));
    window.paint_quad(quad(
        front,
        px(1.6),
        hsla(0.0, 0.0, 0.0, 0.0),
        Edges::all(stroke),
        color,
        BorderStyle::Solid,
    ));
    let mut back = PathBuilder::stroke(stroke);
    back.move_to(icon(4.0, 16.0));
    back.curve_to(icon(2.0, 14.0), icon(2.0, 16.0));
    back.line_to(icon(2.0, 4.0));
    back.curve_to(icon(4.0, 2.0), icon(2.0, 2.0));
    back.line_to(icon(14.0, 2.0));
    back.curve_to(icon(16.0, 4.0), icon(16.0, 2.0));
    if let Ok(path) = back.build() {
        window.paint_path(path, color);
    }
}

/// Lucide-style `</>` code brackets drawn on the same 24-unit grid as `paint_copy_button`.
fn paint_edit_button(window: &mut Window, button: Bounds<Pixels>, color: gpui::Hsla) {
    let unit = button.size.width / 24.0;
    let at = |x: f32, y: f32| point(button.origin.x + unit * x, button.origin.y + unit * y);
    let stroke = px(1.4);
    let mut left = PathBuilder::stroke(stroke);
    left.move_to(at(9.0, 8.0));
    left.line_to(at(5.0, 12.0));
    left.line_to(at(9.0, 16.0));
    if let Ok(path) = left.build() {
        window.paint_path(path, color);
    }
    let mut right = PathBuilder::stroke(stroke);
    right.move_to(at(15.0, 8.0));
    right.line_to(at(19.0, 12.0));
    right.line_to(at(15.0, 16.0));
    if let Ok(path) = right.build() {
        window.paint_path(path, color);
    }
    let mut slash = PathBuilder::stroke(stroke);
    slash.move_to(at(13.3, 6.8));
    slash.line_to(at(10.7, 17.2));
    if let Ok(path) = slash.build() {
        window.paint_path(path, color);
    }
}

/// Lucide-style refresh circular arrow drawn on the same 24-unit grid.
fn paint_refresh_button(window: &mut Window, button: Bounds<Pixels>, color: gpui::Hsla) {
    let unit = button.size.width / 24.0;
    let at = |x: f32, y: f32| point(button.origin.x + unit * x, button.origin.y + unit * y);
    let stroke = px(1.4);
    let mut arc = PathBuilder::stroke(stroke);
    arc.move_to(at(17.5, 10.5));
    arc.curve_to(at(12.0, 6.0), at(16.5, 6.0));
    arc.curve_to(at(6.0, 12.0), at(6.0, 6.0));
    arc.curve_to(at(12.0, 18.0), at(6.0, 18.0));
    arc.curve_to(at(17.2, 14.5), at(15.8, 18.0));
    if let Ok(path) = arc.build() {
        window.paint_path(path, color);
    }
    let mut head = PathBuilder::stroke(stroke);
    head.move_to(at(17.8, 6.6));
    head.line_to(at(17.8, 10.8));
    head.line_to(at(13.6, 10.8));
    if let Ok(path) = head.build() {
        window.paint_path(path, color);
    }
}

/// Split-pane rectangle icon for `DiagramView::Both` (source + live preview).
fn paint_split_button(window: &mut Window, button: Bounds<Pixels>, color: gpui::Hsla) {
    let unit = button.size.width / 24.0;
    let at = |x: f32, y: f32| point(button.origin.x + unit * x, button.origin.y + unit * y);
    let stroke = px(1.35);
    let frame = Bounds::new(at(4.5, 5.5), size(unit * 15.0, unit * 13.0));
    window.paint_quad(quad(
        frame,
        px(2.5),
        hsla(0.0, 0.0, 0.0, 0.0),
        Edges::all(stroke),
        color,
        BorderStyle::Solid,
    ));
    let mut divider = PathBuilder::stroke(stroke);
    divider.move_to(at(12.0, 5.5));
    divider.line_to(at(12.0, 18.5));
    if let Ok(path) = divider.build() {
        window.paint_path(path, color);
    }
}

/// Eye preview icon for `DiagramView::Rendered`.
fn paint_eye_button(window: &mut Window, button: Bounds<Pixels>, color: gpui::Hsla) {
    let unit = button.size.width / 24.0;
    let at = |x: f32, y: f32| point(button.origin.x + unit * x, button.origin.y + unit * y);
    let stroke = px(1.35);
    let mut outline = PathBuilder::stroke(stroke);
    outline.move_to(at(3.5, 12.0));
    outline.curve_to(at(12.0, 6.8), at(6.8, 6.8));
    outline.curve_to(at(20.5, 12.0), at(17.2, 6.8));
    outline.curve_to(at(12.0, 17.2), at(17.2, 17.2));
    outline.curve_to(at(3.5, 12.0), at(6.8, 17.2));
    if let Ok(path) = outline.build() {
        window.paint_path(path, color);
    }
    let pupil = Bounds::new(at(9.8, 9.8), size(unit * 4.4, unit * 4.4));
    window.paint_quad(fill(pupil, color).corner_radii(Corners::all(unit * 2.2)));
}

/// Lucide-style diagonal pencil icon for editing a Diana canvas drawing in place.
fn paint_pencil_button(window: &mut Window, button: Bounds<Pixels>, color: gpui::Hsla) {
    let unit = button.size.width / 24.0;
    let at = |x: f32, y: f32| point(button.origin.x + unit * x, button.origin.y + unit * y);
    let stroke = px(1.35);
    let mut body = PathBuilder::stroke(stroke);
    body.move_to(at(15.2, 6.2));
    body.line_to(at(17.8, 8.8));
    body.line_to(at(9.2, 17.4));
    body.line_to(at(5.8, 18.2));
    body.line_to(at(6.6, 14.8));
    body.close();
    if let Ok(path) = body.build() {
        window.paint_path(path, color);
    }
    let mut collar = PathBuilder::stroke(stroke);
    collar.move_to(at(13.4, 8.0));
    collar.line_to(at(16.0, 10.6));
    if let Ok(path) = collar.build() {
        window.paint_path(path, color);
    }
}
