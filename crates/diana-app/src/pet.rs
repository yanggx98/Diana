//! GPUI overlay view for Diana's desktop pets (**Gemini**, **Claude**, **大肥鱼**, **GPT**).
//!
//! Renders merged pixel runs directly with `window.paint_quad` (zero image assets, crisp at any
//! DPI), supports multiple pets co-existing along the bottom rail of the note pane, tower
//! stacking (Option B: dragging a lower pet tumbles riders above into gravity), gentle autonomous
//! strolling & encounters, clickable time-of-day habitat props, and drops to `0 fps` when
//! dormant, hidden, or unfocused.

use std::time::{Duration, Instant};

use diana_core::pet::{
    BUBBLE_ROWS, HabitatProp, HabitatPropMode, MAX_LIFT_PX, PET_GRID_W, PROP_GRID_H, PROP_GRID_W,
    PerchLedge, PetSpecies, PetState, PetStyle, PixelRun, PropState, TickMode, detach_stack,
    render_prop_runs, stack_depth, step_roster_ecology_with_ledges, sync_perches,
    sync_stack_positions_for_style, try_snap_stack_for_style,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Bounds, Context, DispatchPhase, Global, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render,
    Styled as _, Task, Window, canvas, div, fill, point, px, rgba, size,
};
use gpui_kit::component::ActiveTheme as _;

/// Global desktop pet settings (persisted in `config.toml`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PetSettings {
    pub enabled: bool,
    pub species: Vec<PetSpecies>,
    pub prop_mode: HabitatPropMode,
    pub style: PetStyle,
    pub roam_blocks: bool,
}

impl Default for PetSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            species: PetSpecies::ALL.to_vec(),
            prop_mode: HabitatPropMode::Auto,
            style: PetStyle::Mascot,
            roam_blocks: true,
        }
    }
}

impl Global for PetSettings {}

/// Current desktop pet settings (defaults to enabled with all 4 pets and Auto habitat prop).
pub fn settings(cx: &App) -> PetSettings {
    cx.try_global::<PetSettings>().cloned().unwrap_or_default()
}

/// Logical pixel size in CSS px (`16×12` → `48×36` px, `16×16` → `48×48` px).
const PX: f32 = 3.0;
const PET_W: f32 = PET_GRID_W as f32 * PX;
const PROP_W: f32 = PROP_GRID_W as f32 * PX;
const PROP_H: f32 = PROP_GRID_H as f32 * PX;

/// Spacing between resting pets lined up along the bottom rail.
const SLOT_SPACING: f32 = PET_W + 8.0;
/// Inset from the right and bottom edges of the note pane.
const RIGHT_MARGIN: f32 = 16.0;
const BOTTOM_MARGIN: f32 = 10.0;
/// Gap between the rightmost pet's home spot and the habitat prop on its right.
const PROP_GAP: f32 = 6.0;
/// Distance from the right edge to the rightmost pet's resting right edge when a prop is shown.
const PET_HOME_RIGHT_WITH_PROP: f32 = RIGHT_MARGIN + PROP_W + PROP_GAP;
/// Pointer movement threshold (px) before a press turns into a drag.
const DRAG_THRESHOLD_PX: f32 = 5.0;
/// Hold duration before a press turns into gentle petting.
const PET_HOLD_DURATION: Duration = Duration::from_millis(360);
/// Default horizontal rail travel when pane width has not been measured yet.
const DEFAULT_MAX_TRAVEL_X: f32 = 420.0;

struct DragSession {
    species: PetSpecies,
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

/// Interactive GPUI view hosting all enabled desktop pets and the clickable habitat prop.
pub struct PetView {
    pets: Vec<PetState>,
    started_at: Instant,
    style: PetStyle,
    prop_mode: HabitatPropMode,
    prop: Option<HabitatProp>,
    prop_state: PropState,
    prop_tick: u64,
    visible: bool,
    window_active: bool,
    tick_mode: TickMode,
    tick_task: Option<Task<()>>,
    pet_hold_task: Option<Task<()>>,
    drag: Option<DragSession>,
    max_travel_x: f32,
    max_lift_y: f32,
    roam_blocks: bool,
    pane_bounds: Option<Bounds<Pixels>>,
    raw_perches: Vec<crate::editor::EditorPerch>,
    ledges: Vec<PerchLedge>,
    last_scroll_y: Option<f32>,
    last_world_sync: Instant,
}

impl PetView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let cfg = settings(cx);
        let pets = cfg
            .species
            .iter()
            .enumerate()
            .map(|(i, &sp)| PetState::for_species(sp, 0, -(i as f32) * SLOT_SPACING))
            .collect();
        let visible = cfg.enabled && !cfg.species.is_empty();
        let mut view = Self {
            pets,
            started_at: Instant::now(),
            style: cfg.style,
            prop_mode: cfg.prop_mode,
            prop: cfg.prop_mode.resolve_now(),
            prop_state: PropState::default(),
            prop_tick: 0,
            visible,
            window_active: true,
            tick_mode: TickMode::Off,
            tick_task: None,
            pet_hold_task: None,
            drag: None,
            max_travel_x: DEFAULT_MAX_TRAVEL_X,
            max_lift_y: MAX_LIFT_PX,
            roam_blocks: cfg.roam_blocks,
            pane_bounds: None,
            raw_perches: Vec::new(),
            ledges: Vec::new(),
            last_scroll_y: None,
            last_world_sync: Instant::now(),
        };
        view.sync_timer(cx);
        view
    }

    fn now_ms(&self) -> u64 {
        self.started_at.elapsed().as_millis() as u64
    }

    fn pet_home_right(&self) -> f32 {
        if self.prop.is_some() {
            PET_HOME_RIGHT_WITH_PROP
        } else {
            RIGHT_MARGIN
        }
    }

    /// Synchronizes visibility, active species list, habitat prop mode, pixel style, and block
    /// roaming preference.
    pub fn sync_config(
        &mut self,
        visible: bool,
        species: &[PetSpecies],
        prop_mode: HabitatPropMode,
        style: PetStyle,
        roam_blocks: bool,
        cx: &mut Context<Self>,
    ) {
        let effective_visible = visible && !species.is_empty();
        let species_changed = self.pets.len() != species.len()
            || self
                .pets
                .iter()
                .zip(species.iter())
                .any(|(p, &s)| p.species != s);
        let prop_changed = self.prop_mode != prop_mode;
        let style_changed = self.style != style;
        let roam_changed = self.roam_blocks != roam_blocks;

        if self.visible == effective_visible
            && !species_changed
            && !prop_changed
            && !style_changed
            && !roam_changed
        {
            return;
        }

        if roam_changed {
            self.roam_blocks = roam_blocks;
            if !roam_blocks {
                sync_perches(&mut self.pets, &[], 0.0, 0.016, false);
                sync_stack_positions_for_style(&mut self.pets, self.style);
            }
        }

        if style_changed {
            self.style = style;
            sync_stack_positions_for_style(&mut self.pets, style);
        }

        if prop_changed {
            self.prop_mode = prop_mode;
            self.prop = prop_mode.resolve_now();
        }

        if species_changed {
            let now = self.now_ms();
            let mut next = Vec::with_capacity(species.len());
            for (i, &sp) in species.iter().enumerate() {
                if let Some(existing) = self.pets.iter().find(|p| p.species == sp) {
                    next.push(existing.clone());
                } else {
                    let home_x = (-(i as f32) * SLOT_SPACING).max(-self.max_travel_x);
                    next.push(PetState::for_species(sp, now, home_x));
                }
            }
            if let Some(drag) = &self.drag
                && !species.contains(&drag.species)
            {
                self.drag = None;
                self.pet_hold_task = None;
            }
            self.pets = next;
            sync_stack_positions_for_style(&mut self.pets, self.style);
        }

        self.visible = effective_visible;
        if !effective_visible {
            self.cancel_drag();
        } else {
            self.prop = self.prop_mode.resolve_now();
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
            self.prop = self.prop_mode.resolve_now();
        }
        self.sync_timer(cx);
        cx.notify();
    }

    /// Synchronizes visible document block ledges and scroll movement from the active editor.
    pub fn sync_world(
        &mut self,
        perches: Vec<crate::editor::EditorPerch>,
        scroll_y: Pixels,
        cx: &mut Context<Self>,
    ) {
        if !self.visible {
            self.raw_perches.clear();
            self.ledges.clear();
            self.last_scroll_y = None;
            return;
        }
        let scroll_f = f32::from(scroll_y);
        let scroll_dy = self.last_scroll_y.map_or(0.0, |prev| scroll_f - prev);
        self.last_scroll_y = Some(scroll_f);
        let dt = self.last_world_sync.elapsed().as_secs_f32().max(0.012);
        self.last_world_sync = Instant::now();

        self.raw_perches = perches;
        self.rebuild_ledges();
        if sync_perches(
            &mut self.pets,
            &self.ledges,
            scroll_dy,
            dt,
            self.roam_blocks,
        ) {
            sync_stack_positions_for_style(&mut self.pets, self.style);
            self.sync_timer(cx);
        }
    }

    fn rebuild_ledges(&mut self) {
        self.ledges.clear();
        if !self.roam_blocks {
            return;
        }
        let Some(bounds) = self.pane_bounds else {
            return;
        };
        let home_right = self.pet_home_right();
        let anchor_right = f32::from(bounds.right()) - home_right;
        let anchor_bottom = f32::from(bounds.bottom()) - BOTTOM_MARGIN;
        let pane_top = f32::from(bounds.top());
        let pet_h = (self.style.grid_height() + BUBBLE_ROWS) as f32 * PX;
        let min_x = -self.max_travel_x.max(0.0);

        for p in &self.raw_perches {
            let y_win = f32::from(p.y);
            if y_win - pet_h < pane_top + 12.0 {
                continue;
            }
            let ledge_y = y_win - anchor_bottom;
            if ledge_y > -24.0 {
                continue;
            }
            let left_x = (f32::from(p.left_x) + PET_W - anchor_right).clamp(min_x, 0.0);
            let right_x = (f32::from(p.right_x) - anchor_right).clamp(min_x, 0.0);
            if right_x - left_x >= 4.0 {
                self.ledges.push(PerchLedge {
                    id: p.id,
                    left_x,
                    right_x,
                    y: ledge_y,
                });
            }
        }
    }

    /// Notifies all active pets that the user typed or edited the note.
    pub fn on_typing(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        let now = self.now_ms();
        for pet in &mut self.pets {
            pet.on_typing(now);
        }
        self.sync_timer(cx);
        cx.notify();
    }

    /// Notifies all active pets of a small writing milestone (note saved, etc.).
    pub fn on_celebrate(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        let now = self.now_ms();
        for pet in &mut self.pets {
            pet.on_celebrate(now);
        }
        self.sync_timer(cx);
        cx.notify();
    }

    fn on_prop_click(&mut self, cx: &mut Context<Self>) {
        let Some(prop) = self.prop else {
            return;
        };
        let now = self.now_ms();
        self.prop_state.on_click(prop, now);
        self.sync_timer(cx);
        cx.notify();
    }

    fn pet_mut(&mut self, species: PetSpecies) -> Option<&mut PetState> {
        self.pets.iter_mut().find(|p| p.species == species)
    }

    fn desired_tick_mode(&self) -> TickMode {
        let mut mode = self.pets.iter().fold(TickMode::Off, |acc, p| {
            acc.combine(p.tick_mode(self.visible, self.window_active))
        });
        if self.visible && self.window_active && self.prop_state.is_reacting(self.now_ms()) {
            mode = mode.combine(TickMode::Active);
        }
        mode
    }

    fn cancel_drag(&mut self) {
        self.pet_hold_task = None;
        if let Some(drag) = self.drag.take()
            && drag.moved
        {
            let now = self.now_ms();
            if let Some(pet) = self.pet_mut(drag.species) {
                pet.end_drag(0.0, 0.0, now);
            }
        }
    }

    fn on_left_down(
        &mut self,
        species: PetSpecies,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let now = self.now_ms();
        let Some(pet) = self.pet_mut(species) else {
            return;
        };
        let start_x = pet.offset_x;
        let start_y = pet.offset_y;
        pet.last_activity_ms = now;

        self.prop = self.prop_mode.resolve_now();
        self.drag = Some(DragSession {
            species,
            down_pos: event.position,
            start_x,
            start_y,
            last_pos: event.position,
            last_at: Instant::now(),
            vx: 0.0,
            vy: 0.0,
            moved: false,
            pet_triggered: false,
        });
        self.pet_hold_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PET_HOLD_DURATION).await;
            this.update(cx, |this, cx| {
                let Some(drag) = this.drag.as_mut() else {
                    return;
                };
                if drag.moved || drag.species != species {
                    return;
                }
                drag.pet_triggered = true;
                let now = this.now_ms();
                if let Some(pet) = this.pet_mut(species) {
                    pet.on_pet(now);
                }
                this.sync_timer(cx);
                cx.notify();
            })
            .ok();
        }));
        self.sync_timer(cx);
        cx.notify();
    }

    fn on_right_down(&mut self, species: PetSpecies, cx: &mut Context<Self>) {
        self.pet_hold_task = None;
        let now = self.now_ms();
        self.prop = self.prop_mode.resolve_now();
        if let Some(pet) = self.pet_mut(species) {
            pet.on_feed(now);
        }
        self.sync_timer(cx);
        cx.notify();
    }

    fn on_drag_move(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let now = self.now_ms();
        let max_travel_x = self.max_travel_x;
        let (species, started_now, target_x, target_y) = {
            let Some(drag) = self.drag.as_mut() else {
                return;
            };
            let dx_total = f32::from(pos.x - drag.down_pos.x);
            let dy_total = f32::from(pos.y - drag.down_pos.y);

            let mut started_now = false;
            if !drag.moved && dx_total.hypot(dy_total) >= DRAG_THRESHOLD_PX {
                drag.moved = true;
                started_now = true;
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

            (
                drag.species,
                started_now,
                drag.start_x + dx_total,
                drag.start_y + dy_total,
            )
        };

        if started_now {
            self.pet_hold_task = None;
            // Option B: detaching a pet drops any riders stacked above it into gravity.
            detach_stack(&mut self.pets, species, now);
            if let Some(pet) = self.pet_mut(species) {
                pet.begin_drag(now);
            }
        }
        let max_lift_y = if self.roam_blocks {
            self.max_lift_y
        } else {
            MAX_LIFT_PX
        };
        if let Some(pet) = self.pet_mut(species) {
            pet.drag_to_bounded(target_x, target_y, max_travel_x, max_lift_y);
        }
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
            let stale = drag.last_at.elapsed() > Duration::from_millis(45);
            let (vx, vy) = if stale {
                (0.0, 0.0)
            } else {
                (drag.vx * 0.75, drag.vy * 0.75)
            };
            if try_snap_stack_for_style(&mut self.pets, drag.species, vx, vy, now, self.style)
                .is_none()
                && let Some(pet) = self.pet_mut(drag.species)
            {
                pet.end_drag(vx, vy, now);
            }
        } else if !drag.pet_triggered
            && let Some(pet) = self.pet_mut(drag.species)
        {
            pet.on_poke(now);
        }
        self.sync_timer(cx);
        cx.notify();
    }

    fn sync_timer(&mut self, cx: &mut Context<Self>) {
        let target = self.desired_tick_mode();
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
                        let max_travel = this.max_travel_x;
                        let max_lift = if this.roam_blocks {
                            this.max_lift_y
                        } else {
                            MAX_LIFT_PX
                        };
                        let ledges = this.ledges.clone();
                        let roam_blocks = this.roam_blocks;
                        let step_anim =
                            this.tick_mode != TickMode::Physics || this.prop_tick.is_multiple_of(6);
                        this.prop_tick = this.prop_tick.wrapping_add(1);
                        for pet in &mut this.pets {
                            if pet.airborne {
                                pet.step_physics_with_ledges(dt, max_travel, max_lift, &ledges);
                            }
                            if step_anim {
                                pet.step_tick(now);
                            }
                        }
                        step_roster_ecology_with_ledges(
                            &mut this.pets,
                            dt,
                            now,
                            max_travel,
                            max_lift,
                            &ledges,
                            roam_blocks,
                        );
                        sync_stack_positions_for_style(&mut this.pets, this.style);
                        if this.prop_tick.is_multiple_of(600) {
                            this.prop = this.prop_mode.resolve_now();
                        }
                        let next_mode = this.desired_tick_mode();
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
