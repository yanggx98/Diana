//! GPUI overlay view for Diana's desktop pet (**Gemini**, the starlight cat).
//!
//! Renders merged pixel runs directly with `window.paint_quad` (zero image assets, crisp at any
//! DPI), supports click-to-poke, hold-to-pet, right-click feeding, drag-and-drop bounce physics,
//! day/night habitat props, and drops to `0 fps` when dormant, hidden, or unfocused.

use std::time::{Duration, Instant};

use diana_core::pet::{
    BUBBLE_ROWS, HabitatProp, PET_GRID_H, PET_GRID_W, PROP_GRID_H, PROP_GRID_W, PetState, PixelRun,
    TickMode, render_prop_runs,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Bounds, Context, DispatchPhase, Global, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render,
    Styled as _, Task, Window, canvas, div, fill, point, px, rgba, size,
};
use gpui_kit::component::ActiveTheme as _;

/// Global toggle for showing Gemini in the workspace (persisted in `config.toml`).
pub struct ShowPet(pub bool);

impl Global for ShowPet {}

/// Whether Gemini is enabled in settings (defaults to `true`).
pub fn enabled(cx: &App) -> bool {
    cx.try_global::<ShowPet>().is_none_or(|s| s.0)
}

/// Logical pixel size in CSS px (`16×12` → `48×36` px).
const PX: f32 = 3.0;
const PET_W: f32 = PET_GRID_W as f32 * PX;
const PET_H: f32 = (PET_GRID_H + BUBBLE_ROWS) as f32 * PX;
const PROP_W: f32 = PROP_GRID_W as f32 * PX;
const PROP_H: f32 = PROP_GRID_H as f32 * PX;

/// Inset from the right and bottom edges of the note pane.
const RIGHT_MARGIN: f32 = 16.0;
const BOTTOM_MARGIN: f32 = 10.0;
/// Gap between Gemini's home spot and the habitat prop on its right.
const PROP_GAP: f32 = 6.0;
/// Distance from the right edge to Gemini's resting right edge.
const PET_HOME_RIGHT: f32 = RIGHT_MARGIN + PROP_W + PROP_GAP;
/// Pointer movement threshold (px) before a press turns into a drag.
const DRAG_THRESHOLD_PX: f32 = 5.0;
/// Hold duration before a press turns into gentle petting.
const PET_HOLD_DURATION: Duration = Duration::from_millis(360);
/// Default horizontal rail travel when pane width has not been measured yet.
const DEFAULT_MAX_TRAVEL_X: f32 = 320.0;

struct DragSession {
    down_pos: Point<Pixels>,
    start_x: f32,
    start_y: f32,
    last_pos: Point<Pixels>,
    last_at: Instant,
    vx: f32,
    vy: f32,
    moved: bool,
    pet_triggered: bool,
}

/// Interactive GPUI view hosting Gemini and its time-of-day habitat prop.
pub struct PetView {
    state: PetState,
    started_at: Instant,
    prop: HabitatProp,
    visible: bool,
    window_active: bool,
    tick_mode: TickMode,
    tick_task: Option<Task<()>>,
    pet_hold_task: Option<Task<()>>,
    drag: Option<DragSession>,
    max_travel_x: f32,
}

impl PetView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            state: PetState::new(0),
            started_at: Instant::now(),
            prop: HabitatProp::for_now(),
            visible: enabled(cx),
            window_active: true,
            tick_mode: TickMode::Off,
            tick_task: None,
            pet_hold_task: None,
            drag: None,
            max_travel_x: DEFAULT_MAX_TRAVEL_X,
        };
        view.sync_timer(cx);
        view
    }

    fn now_ms(&self) -> u64 {
        self.started_at.elapsed().as_millis() as u64
    }

    /// Updates whether Gemini is currently visible (enabled in settings and not in minimal mode).
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if !visible {
            self.cancel_drag();
        } else {
            self.prop = HabitatProp::for_now();
        }
        self.sync_timer(cx);
        cx.notify();
    }

    /// Pauses animations when the window loses focus and resumes on activation.
    pub fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.window_active == active {
            return;
        }
        self.window_active = active;
        if !active {
            self.cancel_drag();
        } else {
            self.prop = HabitatProp::for_now();
        }
        self.sync_timer(cx);
        cx.notify();
    }

    /// Notifies Gemini that the user typed or edited the note.
    pub fn on_typing(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        let now = self.now_ms();
        self.state.on_typing(now);
        self.sync_timer(cx);
        cx.notify();
    }

    /// Notifies Gemini of a small writing milestone (note saved, task checked, etc.).
    pub fn on_celebrate(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        let now = self.now_ms();
        self.state.on_celebrate(now);
        self.sync_timer(cx);
        cx.notify();
    }

    fn cancel_drag(&mut self) {
        self.pet_hold_task = None;
        if let Some(drag) = self.drag.take()
            && drag.moved
        {
            let now = self.now_ms();
            self.state.end_drag(0.0, 0.0, now);
        }
    }

    fn on_left_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let now = self.now_ms();
        self.prop = HabitatProp::for_now();
        self.drag = Some(DragSession {
            down_pos: event.position,
            start_x: self.state.offset_x,
            start_y: self.state.offset_y,
            last_pos: event.position,
            last_at: Instant::now(),
            vx: 0.0,
            vy: 0.0,
            moved: false,
            pet_triggered: false,
        });
        // Start a gentle-pet timer; cancelled if the pointer starts dragging or lifts early.
        self.pet_hold_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PET_HOLD_DURATION).await;
            this.update(cx, |this, cx| {
                if let Some(drag) = this.drag.as_mut()
                    && !drag.moved
                {
                    drag.pet_triggered = true;
                    let now = this.now_ms();
                    this.state.on_pet(now);
                    this.sync_timer(cx);
                    cx.notify();
                }
            })
            .ok();
        }));
        self.state.last_activity_ms = now;
        self.sync_timer(cx);
        cx.notify();
    }

    fn on_right_down(&mut self, cx: &mut Context<Self>) {
        self.pet_hold_task = None;
        let now = self.now_ms();
        self.prop = HabitatProp::for_now();
        self.state.on_feed(now);
        self.sync_timer(cx);
        cx.notify();
    }

    fn on_drag_move(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let now = self.now_ms();
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        let dx_total = f32::from(pos.x - drag.down_pos.x);
        let dy_total = f32::from(pos.y - drag.down_pos.y);

        if !drag.moved && dx_total.hypot(dy_total) >= DRAG_THRESHOLD_PX {
            drag.moved = true;
            self.pet_hold_task = None;
            self.state.begin_drag(now);
        }
        if !drag.moved {
            return;
        }

        let now_inst = Instant::now();
        let dt = now_inst
            .duration_since(drag.last_at)
            .as_secs_f32()
            .max(0.004);
        let step_dx = f32::from(pos.x - drag.last_pos.x);
        let step_dy = f32::from(pos.y - drag.last_pos.y);
        drag.vx = drag.vx * 0.45 + (step_dx / dt) * 0.55;
        drag.vy = drag.vy * 0.45 + (step_dy / dt) * 0.55;
        drag.last_pos = pos;
        drag.last_at = now_inst;

        let target_x = drag.start_x + dx_total;
        let target_y = drag.start_y + dy_total;
        self.state.drag_to(target_x, target_y, self.max_travel_x);
        self.sync_timer(cx);
        cx.notify();
    }

    fn on_drag_end(&mut self, cx: &mut Context<Self>) {
        self.pet_hold_task = None;
        let Some(drag) = self.drag.take() else {
            return;
        };
        let now = self.now_ms();
        if drag.moved {
            // Drop stale velocity if pointer paused before releasing.
            let stale = drag.last_at.elapsed() > Duration::from_millis(45);
            let (vx, vy) = if stale {
                (0.0, 0.0)
            } else {
                (drag.vx * 0.75, drag.vy * 0.75)
            };
            self.state.end_drag(vx, vy, now);
        } else if !drag.pet_triggered {
            self.state.on_poke(now);
        }
        self.sync_timer(cx);
        cx.notify();
    }

    fn sync_timer(&mut self, cx: &mut Context<Self>) {
        let target = self.state.tick_mode(self.visible, self.window_active);
        if target == self.tick_mode {
            return;
        }
        self.tick_mode = target;
        self.tick_task = None;

        let Some(interval_ms) = target.interval_ms() else {
            return;
        };
        let interval = Duration::from_millis(interval_ms);
        self.tick_task = Some(cx.spawn(async move |this, cx| {
            let mut last = Instant::now();
            loop {
                cx.background_executor().timer(interval).await;
                let dt = last.elapsed().as_secs_f32();
                last = Instant::now();
                let keep_going = this
                    .update(cx, |this, cx| {
                        let now = this.now_ms();
                        if this.state.airborne {
                            this.state.step_physics(dt, this.max_travel_x);
                        }
                        if this.tick_mode != TickMode::Physics || this.state.tick.is_multiple_of(6)
                        {
                            this.state.step_tick(now);
                        }
                        // Refresh time-of-day prop roughly once a minute while awake.
                        if this.state.tick.is_multiple_of(600) {
                            this.prop = HabitatProp::for_now();
                        }
                        let next_mode = this.state.tick_mode(this.visible, this.window_active);
                        cx.notify();
                        if next_mode != this.tick_mode {
                            this.sync_timer(cx);
                            return false;
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }
}

/// Paints a slice of merged `PixelRun`s relative to `origin`.
fn paint_runs(runs: &[PixelRun], origin: Point<Pixels>, window: &mut Window) {
    for run in runs {
        let rect = Bounds::new(
            point(
                origin.x + px(run.x as f32 * PX),
                origin.y + px(run.y as f32 * PX),
            ),
            size(px(run.len as f32 * PX), px(PX)),
        );
        window.paint_quad(fill(rect, rgba(run.rgba)));
    }
}

impl Render for PetView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            return div().into_any_element();
        }

        let dark_theme = cx.theme().is_dark();
        let pet_runs = self.state.render_runs(dark_theme);
        let prop = self.prop;
        let prop_runs = render_prop_runs(prop, self.state.tick, dark_theme);
        let dragging = self.drag.as_ref().is_some_and(|d| d.moved);
        let has_drag_session = self.drag.is_some();

        let pet_right = (PET_HOME_RIGHT - self.state.offset_x).max(RIGHT_MARGIN);
        let pet_bottom = (BOTTOM_MARGIN - self.state.offset_y).max(BOTTOM_MARGIN);

        let entity_for_rail = cx.entity();
        let entity_for_drag = cx.entity();

        div()
            .absolute()
            .inset_0()
            // Measure note-pane width so horizontal drag stays comfortably inside the pane,
            // and capture window-level pointer move/up while a drag session is active.
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let avail = (f32::from(bounds.size.width) - PET_HOME_RIGHT - PET_W - 16.0)
                            .max(40.0);
                        entity_for_rail.update(cx, |this, _| {
                            this.max_travel_x = avail;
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
            // Time-of-day habitat prop (fixed beside Gemini's home spot)
            .child(
                div()
                    .absolute()
                    .right(px(RIGHT_MARGIN))
                    .bottom(px(BOTTOM_MARGIN))
                    .w(px(PROP_W))
                    .h(px(PROP_H))
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |bounds, _, window, _| {
                                if prop.is_glowing() {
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
                                        fill(outer, rgba(0xf7d5_7700 | outer_a))
                                            .corner_radii(px(22.0)),
                                    );
                                    let inner = Bounds::new(
                                        point(cx_pt - px(12.0), cy_pt - px(12.0)),
                                        size(px(24.0), px(24.0)),
                                    );
                                    window.paint_quad(
                                        fill(inner, rgba(0xfff3_c400 | inner_a))
                                            .corner_radii(px(12.0)),
                                    );
                                }
                                paint_runs(&prop_runs, bounds.origin, window);
                            },
                        )
                        .size_full(),
                    ),
            )
            // Interactive Gemini sprite
            .child(
                div()
                    .id("gemini-pet-actor")
                    .absolute()
                    .right(px(pet_right))
                    .bottom(px(pet_bottom))
                    .w(px(PET_W))
                    .h(px(PET_H))
                    .when(dragging, |d| d.cursor_grabbing())
                    .when(!dragging, |d| d.cursor_grab())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.on_left_down(event, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.on_right_down(cx);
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
                    ),
            )
            .into_any_element()
    }
}
