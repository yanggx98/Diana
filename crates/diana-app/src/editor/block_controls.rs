//! Block controls share their painted rectangles with mouse input and tooltips.

use gpui::{
    AnyElement, App, AppContext, BorderStyle, Bounds, ContentMask, Corners, Edges,
    InteractiveElement, IntoElement, ParentElement, PathBuilder, Pixels, Point, Render,
    SharedString, StatefulInteractiveElement, Styled, TextAlign, TextRun, Window, div, fill, hsla,
    point, px, quad, size,
};

use super::{
    Editor,
    layout::{DiagramView, EditorLayout},
    style::{BlockMetrics, Palette},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Copy(usize),
    Diagram(usize, DiagramView),
    CalloutStyle(usize),
    CalloutFold(usize),
    CalloutIcon(usize),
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
    callout: Option<usize>,
}

impl HoveredBlocks {
    pub fn at(layout: &EditorLayout, bounds: Bounds<Pixels>, at: Point<Pixels>) -> Self {
        let local = at - bounds.origin;
        let width = bounds.size.width;
        Self {
            code: layout.code_box_at(local, width).map(|block| block.first),
            diagram: layout.diagram_box_at(local).map(|block| block.start),
            callout: layout.callout_box_at(local, width).map(|block| block.start),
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
        if editor.block_drag.is_some() || editor.drag.is_some() {
            return Self::default();
        }
        let clip = bounds.intersect(&window.content_mask().bounds);
        let mouse = window.mouse_position();
        let pointer_inside = clip.contains(&mouse) && editor.active_callout_menu.is_none();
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
            if !callout.header_revealed {
                controls.buttons.push(Button::new(
                    Action::CalloutIcon(callout.start),
                    callout.icon_button(&metrics),
                    bounds.origin,
                    "callout_change_icon",
                ));
            }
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
            let menu_open = editor.active_callout_menu == Some(callout.start);
            if menu_open || hovered_blocks.callout == Some(callout.start) {
                let mut button = Button::new(
                    Action::CalloutStyle(callout.start),
                    callout.style_button(width),
                    bounds.origin,
                    "block_callout_style",
                );
                button.selected = menu_open;
                controls.buttons.push(button);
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
                | Action::CalloutStyle(block)
                | Action::CalloutFold(block)
                | Action::CalloutIcon(block) => block,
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

    pub fn paint(&mut self, palette: Palette, window: &mut Window, cx: &mut App) {
        for track in &self.tracks {
            paint_surface(window, *track, palette, 0.04, true, 6.0);
        }
        for button in &self.buttons {
            let hover = self.hovered == Some(button.action);
            let pressed = hover && self.pressed == Some(button.action);
            let quiet = matches!(
                button.action,
                Action::CalloutIcon(_) | Action::CalloutFold(_) | Action::Diagram(..)
            );
            if !quiet || hover || button.selected {
                let radius = if matches!(button.action, Action::Diagram(..)) {
                    4.0
                } else {
                    6.0
                };
                paint_surface(
                    window,
                    button.bounds,
                    palette,
                    if pressed {
                        0.22
                    } else if hover {
                        0.14
                    } else if button.selected {
                        0.10
                    } else {
                        0.04
                    },
                    !matches!(button.action, Action::CalloutIcon(_)),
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
                    paint_copy_button(window, button.bounds, button.selected, &palette)
                }
                Action::CalloutStyle(_) => {
                    let center = button.bounds.center();
                    for x in [-4.0, 0.0, 4.0] {
                        let dot = Bounds::new(
                            center + point(px(x - 1.0), -px(1.0)),
                            size(px(2.0), px(2.0)),
                        );
                        window.paint_quad(fill(dot, color).corner_radii(Corners::all(px(1.0))));
                    }
                }
                Action::CalloutFold(_) => {
                    let center = button.bounds.center();
                    let offsets = if button.label == "block_expand" {
                        [(-2.5, -4.0), (2.0, 0.0), (-2.5, 4.0)]
                    } else {
                        [(-4.0, -2.5), (0.0, 2.0), (4.0, -2.5)]
                    };
                    let [left, middle, right] = offsets.map(|(x, y)| center + point(px(x), px(y)));
                    let mut path = PathBuilder::stroke(px(1.6));
                    path.move_to(left);
                    path.line_to(middle);
                    path.line_to(right);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                }
                Action::Diagram(..) => {
                    let label = SharedString::from(crate::i18n::tr(button.label));
                    let run = TextRun {
                        len: label.len(),
                        font: window.text_style().font(),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line = window
                        .text_system()
                        .shape_line(label, px(11.0), &[run], None);
                    let clip = button.bounds.intersect(&window.content_mask().bounds);
                    window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                        line.paint(
                            button.bounds.origin,
                            button.bounds.size.height,
                            TextAlign::Center,
                            Some(button.bounds.size.width),
                            window,
                            cx,
                        )
                        .ok();
                    });
                }
                Action::CalloutIcon(_) => {}
            }
        }
        if let Some(input) = &mut self.input {
            input.paint(window, cx);
        }
    }
}

struct Tooltip {
    label: SharedString,
    palette: Palette,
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

fn paint_copy_button(window: &mut Window, button: Bounds<Pixels>, copied: bool, palette: &Palette) {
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
        palette.marker,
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
        window.paint_path(path, palette.marker);
    }
}
