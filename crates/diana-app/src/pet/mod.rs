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
use gpui::{
    App, Bounds, Context, DispatchPhase, Global, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, Task, Window, canvas, div, fill, point,
    px, rgba, size,
};

mod animation;
mod behavior;
mod interaction;
mod render;
pub use render::paint_preview;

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
}
