use super::*;

use gpui::prelude::FluentBuilder as _;
use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};
use gpui_kit::component::ActiveTheme as _;

/// Paints a slice of merged `PixelRun`s relative to `origin` with pixel size `scale`.
fn paint_runs_scaled(runs: &[PixelRun], origin: Point<Pixels>, scale: f32, window: &mut Window) {
    for run in runs {
        let rect = Bounds::new(
            point(
                origin.x + px(run.x as f32 * scale),
                origin.y + px(run.y as f32 * scale),
            ),
            size(px(run.len as f32 * scale), px(scale)),
        );
        window.paint_quad(fill(rect, rgba(run.rgba)));
    }
}

/// Paints a slice of merged `PixelRun`s relative to `origin`.
fn paint_runs(runs: &[PixelRun], origin: Point<Pixels>, window: &mut Window) {
    paint_runs_scaled(runs, origin, PX, window);
}

/// Paints a static idle preview of `species` in `style` (used in Settings > Pets).
pub fn paint_preview(
    species: PetSpecies,
    style: PetStyle,
    dark_theme: bool,
    scale: f32,
    origin: Point<Pixels>,
    window: &mut Window,
) {
    let mut pet = PetState::for_species(species, 0, 0.0);
    pet.tick = 0;
    let runs = pet.render_runs_in_style(style, dark_theme);
    let adjusted = point(origin.x, origin.y - px(BUBBLE_ROWS as f32 * scale));
    paint_runs_scaled(&runs, adjusted, scale, window);
}

impl Render for PetView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible || self.pets.is_empty() {
            return div().into_any_element();
        }

        let dark_theme = cx.theme().is_dark();
        let now = self.now_ms();
        let home_right = self.pet_home_right();
        let prop_view = self.prop.map(|prop| {
            let prop_runs =
                render_prop_runs(prop, self.prop_state, self.prop_tick, now, dark_theme);
            let glowing = self.prop_state.is_glowing(prop);
            div()
                .id("diana-pet-prop")
                .absolute()
                .right(px(RIGHT_MARGIN))
                .bottom(px(BOTTOM_MARGIN))
                .w(px(PROP_W))
                .h(px(PROP_H))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.on_prop_click(cx);
                    }),
                )
                .child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, _| {
                            if glowing {
                                let (outer_a, inner_a) = if dark_theme {
                                    (0x1a, 0x30)
                                } else {
                                    (0x12, 0x20)
                                };
                                let cx_pt = bounds.origin.x + px(PROP_W * 0.5);
                                let cy_pt = bounds.origin.y + px(PROP_H * 0.30);
                                let outer = Bounds::new(
                                    point(cx_pt - px(22.0), cy_pt - px(22.0)),
                                    size(px(44.0), px(44.0)),
                                );
                                window.paint_quad(
                                    fill(outer, rgba(0xf7d5_7700 | outer_a)).corner_radii(px(22.0)),
                                );
                                let inner = Bounds::new(
                                    point(cx_pt - px(12.0), cy_pt - px(12.0)),
                                    size(px(24.0), px(24.0)),
                                );
                                window.paint_quad(
                                    fill(inner, rgba(0xfff3_c400 | inner_a)).corner_radii(px(12.0)),
                                );
                            }
                            paint_runs(&prop_runs, bounds.origin, window);
                        },
                    )
                    .size_full(),
                )
        });

        let dragging_species = self.drag.as_ref().filter(|d| d.moved).map(|d| d.species);
        let has_drag_session = self.drag.is_some();

        let entity_for_rail = cx.entity();
        let entity_for_drag = cx.entity();

        // Draw lower tower members before upper riders (and dragging pet on top).
        let mut draw_order: Vec<usize> = (0..self.pets.len()).collect();
        draw_order.sort_by_key(|&i| {
            let sp = self.pets[i].species;
            let drag_top = usize::from(dragging_species == Some(sp)) * 10;
            stack_depth(&self.pets, sp) + drag_top
        });

        let style = self.style;
        let pet_h = (style.grid_height() + BUBBLE_ROWS) as f32 * PX;
        let pet_nodes: Vec<_> = draw_order
            .into_iter()
            .map(|idx| {
                let pet = &self.pets[idx];
                let species = pet.species;
                let pet_runs = pet.render_runs_in_style(style, dark_theme);
                let pet_right = (home_right - pet.offset_x).max(RIGHT_MARGIN);
                let pet_bottom = (BOTTOM_MARGIN - pet.offset_y).max(BOTTOM_MARGIN);
                let is_dragging = dragging_species == Some(species);

                div()
                    .id(("diana-pet-actor", species as usize))
                    .absolute()
                    .right(px(pet_right))
                    .bottom(px(pet_bottom))
                    .w(px(PET_W))
                    .h(px(pet_h))
                    .when(is_dragging, |d| d.cursor_grabbing())
                    .when(!is_dragging, |d| d.cursor_grab())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.on_left_down(species, event, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.on_right_down(species, cx);
                        }),
                    )
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |bounds, _, window, _| {
                                paint_runs(&pet_runs, bounds.origin, window);
                            },
                        )
                        .size_full(),
                    )
            })
            .collect();

        div()
            .absolute()
            .inset_0()
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let avail =
                            (f32::from(bounds.size.width) - home_right - PET_W - 16.0).max(40.0);
                        let lift = (f32::from(bounds.size.height) - BOTTOM_MARGIN - pet_h - 8.0)
                            .max(MAX_LIFT_PX);
                        entity_for_rail.update(cx, |this, _| {
                            this.pane_bounds = Some(bounds);
                            this.max_travel_x = avail;
                            this.max_lift_y = lift;
                            for pet in &mut this.pets {
                                if pet.offset_x < -avail {
                                    pet.offset_x = -avail;
                                }
                            }
                            this.rebuild_ledges();
                            sync_stack_positions_for_style(&mut this.pets, this.style);
                        });
                    },
                    move |_, _, window, _| {
                        if !has_drag_session {
                            return;
                        }
                        let move_entity = entity_for_drag.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                move_entity.update(cx, |this, cx| {
                                    this.on_drag_move(event.position, cx);
                                });
                            }
                        });
                        let up_entity = entity_for_drag.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                                up_entity.update(cx, |this, cx| {
                                    this.on_drag_end(cx);
                                });
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .children(prop_view)
            .children(pet_nodes)
            .into_any_element()
    }
}
