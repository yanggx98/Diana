//! UI-free model for Diana's desktop pets (**Gemini**, **Claude**, **澶ц偉楸?*, **GPT**):
//! pixel-art sprite frames, day/night habitat props, animation & sleep state machine,
//! and multi-pet drag/bounce physics.

use chrono::Timelike as _;

/// Logical pixel width of every pet sprite grid.
pub const PET_GRID_W: usize = 16;
/// Logical pixel height of the boxy mascot (`Mascot`) sprite grid.
pub const PET_GRID_H: usize = 12;
/// Logical pixel height of the square big-head 9px-body (`Chibi`) sprite grid.
pub const CHIBI_GRID_H: usize = 16;
/// Extra logical rows reserved above a pet for emotion bubbles (`heart`, `star`, `spout`, `Zzz`).
pub const BUBBLE_ROWS: usize = 5;
/// Logical pixel width of a habitat prop sprite.
pub const PROP_GRID_W: usize = 8;
/// Logical pixel height of a habitat prop sprite.
pub const PROP_GRID_H: usize = 9;

/// Idle time before a pet yawns and curls up to sleep (45 s).
pub const DOZE_AFTER_MS: u64 = 45_000;
/// Time spent softly breathing in `Sleep` before entering `0fps` `Dormant` mode (25 s).
pub const DORMANT_AFTER_SLEEP_MS: u64 = 25_000;
/// Duration of the yawn transition before entering `Sleep`.
pub const YAWN_MS: u64 = 1_200;
/// How long typing keeps pets in the `Writing` pose after the last edit.
pub const WRITING_HOLD_MS: u64 = 1_500;
/// Default duration of a happy celebration (poke / save / task toggle).
pub const HAPPY_MS: u64 = 1_100;
/// Duration of the affectionate `Petting` pose.
pub const PETTING_MS: u64 = 1_400;
/// Duration of the snack `Feeding` pose.
pub const FEEDING_MS: u64 = 2_000;

/// Gravity acceleration in logical px/s虏 when dropped from a drag.
const GRAVITY: f32 = 1_650.0;
/// Restitution factor on landing bounce.
const BOUNCE_DAMPING: f32 = 0.34;
/// Minimum downward speed required to bounce again.
const MIN_BOUNCE_VY: f32 = 95.0;
/// Horizontal drag factor per second while airborne.
const AIR_FRICTION: f32 = 2.8;
/// Maximum height (negative Y) a pet can be lifted above its resting rail when no custom
/// viewport ceiling is provided.
pub const MAX_LIFT_PX: f32 = 160.0;
/// Scroll speed threshold (px/s) above which a perched pet gets a gentle inertia hop.
const SCROLL_HOP_THRESHOLD_PX_S: f32 = 900.0;
/// Maximum number of pets autonomously perching on the same ledge at once.
const MAX_PETS_PER_LEDGE: usize = 2;

/// A horizontal ledge on a visible document block (horizontal rule, code block, callout, image,
/// diagram, or link card) that a pet can land and walk on.
///
/// Coordinates use the same bottom-right anchor frame as [`PetState::offset_x`] /
/// [`PetState::offset_y`]: `left_x <= right_x <= 0.0` bound the allowed `offset_x`, and `y < 0.0`
/// is the resting `offset_y` above the bottom rail.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerchLedge {
    pub id: u64,
    pub left_x: f32,
    pub right_x: f32,
    pub y: f32,
}
/// Vertical height (px) added per stacked rider in a `Mascot` tower (`10 * PX`).
pub const STACK_STEP_Y: f32 = 30.0;
/// Vertical height (px) added per stacked rider in a `Chibi` tower (`14 * PX`).
pub const CHIBI_STACK_STEP_Y: f32 = 42.0;

/// Pixel-art visual style for desktop pets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PetStyle {
    /// `16 脳 12` boxy mascot creature form.
    #[default]
    Mascot,
    /// `16 脳 16` square big-head humanoid chibi with a 3脳3 (9-pixel) body and 2px hands/feet.
    Chibi,
}

impl PetStyle {
    pub const ALL: [Self; 2] = [Self::Mascot, Self::Chibi];

    pub fn id(self) -> &'static str {
        match self {
            Self::Mascot => "mascot",
            Self::Chibi => "chibi",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "mascot" => Some(Self::Mascot),
            "chibi" => Some(Self::Chibi),
            _ => None,
        }
    }

    /// Logical grid height for this style (`12` for `Mascot`, `16` for `Chibi`).
    pub fn grid_height(self) -> usize {
        match self {
            Self::Mascot => PET_GRID_H,
            Self::Chibi => CHIBI_GRID_H,
        }
    }

    /// Vertical stacking step (px) per rider for this style.
    pub fn stack_step_y(self) -> f32 {
        match self {
            Self::Mascot => STACK_STEP_Y,
            Self::Chibi => CHIBI_STACK_STEP_Y,
        }
    }
}
/// Maximum number of pets in a single tower.
pub const MAX_STACK_HEIGHT: usize = 5;
/// Gentle strolling speed along the bottom rail (px/s).
const WALK_SPEED_PX_S: f32 = 26.0;
/// Cooldown between encounter reactions on the same pet (ms).
const ENCOUNTER_COOLDOWN_MS: u64 = 4_500;
/// Duration of a click reaction on a habitat prop (ms).
pub const PROP_REACT_MS: u64 = 700;

/// Supported desktop pet species in Diana.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PetSpecies {
    /// Starlight cat (C1 no-bow clean version).
    Gemini,
    /// Sunburst terracotta crab (Crab 1 classic version).
    Claude,
    /// Clean ahoge chubby whale (Whale 2 鈥?澶ц偉楸?.
    Whale,
    /// Spread-wing frost-white dragon (GPT 2).
    Gpt,
    /// Roxy Migurdia (娲涚惇甯?鈥?Water King-tier mage with witch hat and twin blue braids).
    Roxy,
    /// Eris Boreas Greyrat (艾莉丝) — Crimson-haired swordswoman with black headband & ahoge.
    Eris,
    /// Sylphiette Greyrat (希露菲) — Silver-white-haired elf with pointed ears and cream tunic.
    Sylphy,
}

impl PetSpecies {
    /// All built-in species in display order.
    pub const ALL: [Self; 7] = [
        Self::Gemini,
        Self::Claude,
        Self::Whale,
        Self::Gpt,
        Self::Roxy,
        Self::Eris,
        Self::Sylphy,
    ];

    /// Stable identifier saved in `config.toml`.
    pub fn id(self) -> &'static str {
        match self {
            Self::Gemini => "gemini",
            Self::Claude => "claude",
            Self::Whale => "whale",
            Self::Gpt => "gpt",
            Self::Roxy => "roxy",
            Self::Eris => "eris",
            Self::Sylphy => "sylphy",
        }
    }

    /// Parses a species ID from `config.toml`.
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "gemini" => Some(Self::Gemini),
            "claude" => Some(Self::Claude),
            "whale" | "deepseek" => Some(Self::Whale),
            "gpt" => Some(Self::Gpt),
            "roxy" => Some(Self::Roxy),
            "eris" => Some(Self::Eris),
            "sylphy" | "sylphiette" => Some(Self::Sylphy),
            _ => None,
        }
    }

    /// Default celebration emotion icon for this species.
    pub fn celebration_emotion(self) -> Emotion {
        match self {
            Self::Gemini => Emotion::Star,
            Self::Claude => Emotion::Sun,
            Self::Whale => Emotion::Spout,
            Self::Gpt => Emotion::Frost,
            Self::Roxy => Emotion::Spout,
            Self::Eris => Emotion::Sun,
            Self::Sylphy => Emotion::Heart,
        }
    }

    /// Initial phase offset in ticks so co-present pets breathe naturally out of lockstep.
    pub fn initial_tick_offset(self) -> u64 {
        match self {
            Self::Gemini => 0,
            Self::Claude => 3,
            Self::Whale => 7,
            Self::Gpt => 11,
            Self::Roxy => 15,
            Self::Eris => 19,
            Self::Sylphy => 23,
        }
    }
}

/// A single horizontal run of identical-color pixels in logical grid coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRun {
    pub x: i32,
    pub y: i32,
    pub len: usize,
    /// Packed `0xRRGGBBAA` color.
    pub rgba: u32,
}

/// Floating emotion icon shown above a pet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emotion {
    Heart,
    Star,
    Sun,
    Spout,
    Frost,
    Note,
    Bang,
    Zzz,
}

/// User preference for the time-of-day habitat prop beside the pets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HabitatPropMode {
    #[default]
    Auto,
    Off,
    Coffee,
    Books,
    Plant,
    Lamp,
}

impl HabitatPropMode {
    pub const ALL: [Self; 6] = [
        Self::Auto,
        Self::Off,
        Self::Coffee,
        Self::Books,
        Self::Plant,
        Self::Lamp,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "off",
            Self::Coffee => "coffee",
            Self::Books => "books",
            Self::Plant => "plant",
            Self::Lamp => "lamp",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "auto" => Some(Self::Auto),
            "off" => Some(Self::Off),
            "coffee" => Some(Self::Coffee),
            "books" => Some(Self::Books),
            "plant" => Some(Self::Plant),
            "lamp" => Some(Self::Lamp),
            _ => None,
        }
    }

    /// Resolves the active prop (or `None` when disabled) for the given 24-hour clock hour.
    pub fn resolve_for_hour(self, hour: u32) -> Option<HabitatProp> {
        match self {
            Self::Auto => Some(HabitatProp::for_hour(hour)),
            Self::Off => None,
            Self::Coffee => Some(HabitatProp::Coffee),
            Self::Books => Some(HabitatProp::Books),
            Self::Plant => Some(HabitatProp::Plant),
            Self::Lamp => Some(HabitatProp::Lamp),
        }
    }

    /// Resolves the active prop for the current local system time.
    pub fn resolve_now(self) -> Option<HabitatProp> {
        self.resolve_for_hour(chrono::Local::now().hour())
    }
}

/// Interactive runtime state for the habitat prop (lamp switch & click reaction).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropState {
    pub lamp_on: bool,
    pub react_until_ms: u64,
}

impl Default for PropState {
    fn default() -> Self {
        Self {
            lamp_on: true,
            react_until_ms: 0,
        }
    }
}

impl PropState {
    /// Handles a left-click on the currently displayed habitat prop.
    pub fn on_click(&mut self, prop: HabitatProp, now_ms: u64) {
        if matches!(prop, HabitatProp::Lamp) {
            self.lamp_on = !self.lamp_on;
        }
        self.react_until_ms = now_ms.saturating_add(PROP_REACT_MS);
    }

    pub fn is_reacting(&self, now_ms: u64) -> bool {
        now_ms < self.react_until_ms
    }

    pub fn is_glowing(&self, prop: HabitatProp) -> bool {
        prop.is_glowing() && self.lamp_on
    }
}

/// Small pixel prop placed beside the pets, chosen from the local time of day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HabitatProp {
    /// 06:00鈥?1:59: steaming morning coffee cup.
    Coffee,
    /// 12:00鈥?7:59: mini stack of notebooks.
    Books,
    /// 18:00鈥?0:59: small potted succulent.
    Plant,
    /// 21:00鈥?5:59: warm glowing desk lamp.
    Lamp,
}

impl HabitatProp {
    /// Picks the habitat prop for a 24-hour clock hour (`0..=23`).
    pub fn for_hour(hour: u32) -> Self {
        match hour {
            6..=11 => Self::Coffee,
            12..=17 => Self::Books,
            18..=20 => Self::Plant,
            _ => Self::Lamp,
        }
    }

    /// Picks the habitat prop for the current local system time.
    pub fn for_now() -> Self {
        Self::for_hour(chrono::Local::now().hour())
    }

    /// Whether this prop casts a soft warm glow (used by the night desk lamp).
    pub fn is_glowing(self) -> bool {
        matches!(self, Self::Lamp)
    }
}

/// Desired animation timer cadence for the UI layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TickMode {
    /// 60 fps (`16 ms`) while falling/bouncing after a drag release.
    Physics,
    /// 10 fps (`100 ms`) during active poses and idle breathing.
    Active,
    /// 2.5 fps (`400 ms`) during soft sleep breathing + floating `Zzz`.
    Sleep,
    /// `0 fps`: timer completely stopped (dormant, hidden, or window inactive).
    Off,
}

impl TickMode {
    /// Timer interval in milliseconds, or `None` when `Off`.
    pub fn interval_ms(self) -> Option<u64> {
        match self {
            Self::Physics => Some(16),
            Self::Active => Some(100),
            Self::Sleep => Some(400),
            Self::Off => None,
        }
    }

    /// Returns the faster (more urgent) of two tick modes.
    pub fn combine(self, other: Self) -> Self {
        match (self, other) {
            (Self::Physics, _) | (_, Self::Physics) => Self::Physics,
            (Self::Active, _) | (_, Self::Active) => Self::Active,
            (Self::Sleep, _) | (_, Self::Sleep) => Self::Sleep,
            (Self::Off, Self::Off) => Self::Off,
        }
    }
}

/// Current behavioral state of a pet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PetMood {
    Idle,
    Walk { until_ms: u64, dir: i8 },
    Writing { until_ms: u64 },
    Happy { until_ms: u64, emotion: Emotion },
    Petting { until_ms: u64 },
    Feeding { until_ms: u64 },
    Dragging,
    Yawn { until_ms: u64 },
    Sleep { since_ms: u64 },
    Dormant,
}

/// Complete UI-free state of a single desktop pet (species, animation, sleep lifecycle, physics).
#[derive(Clone, Debug)]
pub struct PetState {
    pub species: PetSpecies,
    pub mood: PetMood,
    pub tick: u64,
    pub last_activity_ms: u64,
    /// Horizontal offset from the right-hand anchor (`<= 0.0`, where `0.0` is right-aligned).
    pub offset_x: f32,
    /// Vertical offset above the resting floor (`<= 0.0`, where `0.0` is on the floor).
    pub offset_y: f32,
    pub vx: f32,
    pub vy: f32,
    pub airborne: bool,
    /// The pet directly underneath this one when stacked in a tower.
    pub stacked_on: Option<PetSpecies>,
    /// Earliest timestamp (ms) when this pet may trigger another stroll.
    pub next_stroll_ms: u64,
    /// Earliest timestamp (ms) when this pet may trigger another encounter reaction.
    pub encounter_cooldown_until_ms: u64,
    /// Document block ledge this pet is currently perched on (`None` when on the floor or airborne).
    pub perch_id: Option<u64>,
    /// Earliest timestamp (ms) when this pet may autonomously jump onto a document block.
    pub next_perch_ms: u64,
    /// Timestamp (ms) after which a perched pet will hop back down to the bottom rail (`0` = none).
    pub perch_until_ms: u64,
    /// Ledge ID to ignore briefly right after hopping off it so gravity doesn't immediately re-catch it.
    pub ignore_perch_id: Option<u64>,
    /// True while airborne on an autonomous jump toward a document block ledge (skips horizontal
    /// air drag so long jumps across wide/fullscreen viewports reach their target accurately).
    pub perch_jump: bool,
}

impl Default for PetState {
    fn default() -> Self {
        Self::new(0)
    }
}

impl PetState {
    pub fn new(now_ms: u64) -> Self {
        Self::for_species(PetSpecies::Gemini, now_ms, 0.0)
    }

    pub fn for_species(species: PetSpecies, now_ms: u64, home_offset_x: f32) -> Self {
        let stroll_delay = 10_000 + species.initial_tick_offset() * 1_100;
        let perch_delay = 16_000 + species.initial_tick_offset() * 2_300;
        Self {
            species,
            mood: PetMood::Idle,
            tick: species.initial_tick_offset(),
            last_activity_ms: now_ms,
            offset_x: home_offset_x.min(0.0),
            offset_y: 0.0,
            vx: 0.0,
            vy: 0.0,
            airborne: false,
            stacked_on: None,
            next_stroll_ms: now_ms.saturating_add(stroll_delay),
            encounter_cooldown_until_ms: 0,
            perch_id: None,
            next_perch_ms: now_ms.saturating_add(perch_delay),
            perch_until_ms: 0,
            ignore_perch_id: None,
            perch_jump: false,
        }
    }

    /// Returns the animation timer cadence needed right now.
    pub fn tick_mode(&self, visible: bool, window_active: bool) -> TickMode {
        if !visible {
            return TickMode::Off;
        }
        if self.airborne {
            return TickMode::Physics;
        }
        if !window_active {
            return TickMode::Off;
        }
        match self.mood {
            PetMood::Dormant => TickMode::Off,
            PetMood::Sleep { .. } => TickMode::Sleep,
            _ => TickMode::Active,
        }
    }

    /// Wakes the pet if sleeping/dormant and marks recent user activity.
    fn touch_activity(&mut self, now_ms: u64) {
        self.last_activity_ms = now_ms;
        if matches!(
            self.mood,
            PetMood::Yawn { .. } | PetMood::Sleep { .. } | PetMood::Dormant
        ) {
            self.mood = PetMood::Idle;
        }
    }

    /// Called when the user types or edits in the note.
    pub fn on_typing(&mut self, now_ms: u64) {
        self.last_activity_ms = now_ms;
        if matches!(self.mood, PetMood::Dragging | PetMood::Feeding { .. }) {
            return;
        }
        self.mood = PetMood::Writing {
            until_ms: now_ms.saturating_add(WRITING_HOLD_MS),
        };
    }

    /// Called when a note finishes saving or a task checkbox is toggled.
    pub fn on_celebrate(&mut self, now_ms: u64) {
        self.last_activity_ms = now_ms;
        if matches!(self.mood, PetMood::Dragging) {
            return;
        }
        self.mood = PetMood::Happy {
            until_ms: now_ms.saturating_add(HAPPY_MS),
            emotion: self.species.celebration_emotion(),
        };
    }

    /// Called on a quick left-click poke.
    pub fn on_poke(&mut self, now_ms: u64) {
        self.touch_activity(now_ms);
        self.mood = PetMood::Happy {
            until_ms: now_ms.saturating_add(HAPPY_MS),
            emotion: Emotion::Heart,
        };
    }

    /// Called after holding the pointer on the pet for a gentle pet.
    pub fn on_pet(&mut self, now_ms: u64) {
        self.touch_activity(now_ms);
        self.mood = PetMood::Petting {
            until_ms: now_ms.saturating_add(PETTING_MS),
        };
    }

    /// Called on right-click to feed a snack.
    pub fn on_feed(&mut self, now_ms: u64) {
        self.touch_activity(now_ms);
        self.mood = PetMood::Feeding {
            until_ms: now_ms.saturating_add(FEEDING_MS),
        };
    }

    /// Starts dragging this pet with the pointer.
    pub fn begin_drag(&mut self, now_ms: u64) {
        self.touch_activity(now_ms);
        self.mood = PetMood::Dragging;
        self.airborne = false;
        self.vx = 0.0;
        self.vy = 0.0;
        self.perch_id = None;
        self.perch_until_ms = 0;
        self.ignore_perch_id = None;
        self.perch_jump = false;
    }

    /// Updates position while being dragged (clamped to [`MAX_LIFT_PX`]).
    pub fn drag_to(&mut self, offset_x: f32, offset_y: f32, max_travel_x: f32) {
        self.drag_to_bounded(offset_x, offset_y, max_travel_x, MAX_LIFT_PX);
    }

    /// Updates position while being dragged with a dynamic viewport ceiling `max_lift_y`.
    pub fn drag_to_bounded(
        &mut self,
        offset_x: f32,
        offset_y: f32,
        max_travel_x: f32,
        max_lift_y: f32,
    ) {
        let lo_x = -max_travel_x.max(0.0);
        self.offset_x = offset_x.clamp(lo_x, 0.0);
        self.offset_y = offset_y.clamp(-max_lift_y.max(MAX_LIFT_PX), 0.0);
    }

    /// Releases a drag with an optional throw velocity (px/s).
    pub fn end_drag(&mut self, vx: f32, vy: f32, now_ms: u64) {
        self.last_activity_ms = now_ms;
        self.mood = PetMood::Idle;
        self.vx = vx.clamp(-650.0, 650.0);
        self.vy = vy.clamp(-650.0, 400.0);
        self.perch_jump = false;
        self.airborne = self.offset_y < -0.5 || self.vx.abs() > 20.0 || self.vy < -20.0;
        if !self.airborne {
            self.offset_y = 0.0;
            self.vx = 0.0;
            self.vy = 0.0;
        }
    }

    /// Advances the animation tick and mood/sleep transitions.
    pub fn step_tick(&mut self, now_ms: u64) {
        self.tick = self.tick.wrapping_add(1);
        match self.mood {
            PetMood::Writing { until_ms }
            | PetMood::Happy { until_ms, .. }
            | PetMood::Petting { until_ms }
            | PetMood::Feeding { until_ms }
            | PetMood::Walk { until_ms, .. } => {
                if now_ms >= until_ms {
                    self.mood = PetMood::Idle;
                }
            }
            PetMood::Yawn { until_ms } => {
                if now_ms >= until_ms {
                    self.mood = PetMood::Sleep { since_ms: now_ms };
                }
            }
            PetMood::Sleep { since_ms } => {
                if now_ms.saturating_sub(since_ms) >= DORMANT_AFTER_SLEEP_MS {
                    self.mood = PetMood::Dormant;
                }
            }
            PetMood::Idle => {
                if !self.airborne && now_ms.saturating_sub(self.last_activity_ms) >= DOZE_AFTER_MS {
                    self.mood = PetMood::Yawn {
                        until_ms: now_ms.saturating_add(YAWN_MS),
                    };
                }
            }
            PetMood::Dragging | PetMood::Dormant => {}
        }
    }

    /// Steps simple gravity + bounce physics when airborne. Returns `true` while still moving.
    pub fn step_physics(&mut self, dt_secs: f32, max_travel_x: f32) -> bool {
        self.step_physics_with_ledges(dt_secs, max_travel_x, MAX_LIFT_PX, &[])
    }

    /// Steps gravity + bounce physics with optional document block ledges that the pet can land on.
    /// Returns `true` while still moving.
    pub fn step_physics_with_ledges(
        &mut self,
        dt_secs: f32,
        max_travel_x: f32,
        max_lift_y: f32,
        ledges: &[PerchLedge],
    ) -> bool {
        if !self.airborne {
            return false;
        }
        let dt = dt_secs.clamp(0.001, 0.05);
        let lo_x = -max_travel_x.max(0.0);
        let ceiling_y = -max_lift_y.max(MAX_LIFT_PX);
        let prev_y = self.offset_y;

        self.vy += GRAVITY * dt;
        self.offset_x += self.vx * dt;
        self.offset_y += self.vy * dt;

        // Horizontal air drag and rail walls (autonomous perch jumps fly a clean drag-free arc)
        if !self.perch_jump {
            let drag = (1.0 - AIR_FRICTION * dt).max(0.0);
            self.vx *= drag;
        }
        if self.offset_x < lo_x {
            self.offset_x = lo_x;
            self.vx = -self.vx * 0.45;
        } else if self.offset_x > 0.0 {
            self.offset_x = 0.0;
            self.vx = -self.vx * 0.45;
        }

        // Ceiling clamp
        if self.offset_y < ceiling_y {
            self.offset_y = ceiling_y;
            if self.vy < 0.0 {
                self.vy = 0.0;
            }
        }

        // Document block ledge landing while descending
        if self.vy > 0.0
            && let Some(ledge) = ledges
                .iter()
                .filter(|l| {
                    Some(l.id) != self.ignore_perch_id
                        && self.offset_x >= l.left_x - 6.0
                        && self.offset_x <= l.right_x + 6.0
                        && prev_y <= l.y + 4.0
                        && self.offset_y >= l.y
                })
                .min_by(|a, b| a.y.total_cmp(&b.y))
        {
            self.offset_y = ledge.y;
            self.offset_x = self.offset_x.clamp(ledge.left_x, ledge.right_x);
            let was_perch_jump = self.perch_jump;
            self.perch_jump = false;
            if self.vy > MIN_BOUNCE_VY * 1.15 {
                self.vy = -self.vy * (BOUNCE_DAMPING * 0.85);
                if was_perch_jump {
                    self.vx = 0.0;
                } else {
                    self.vx *= 0.65;
                }
            } else {
                self.vy = 0.0;
                self.vx = 0.0;
                self.airborne = false;
                self.perch_id = Some(ledge.id);
                self.ignore_perch_id = None;
            }
            return self.airborne;
        }

        // Floor bounce
        if self.offset_y >= 0.0 {
            self.offset_y = 0.0;
            self.perch_id = None;
            self.ignore_perch_id = None;
            self.perch_jump = false;
            if self.vy > MIN_BOUNCE_VY {
                self.vy = -self.vy * BOUNCE_DAMPING;
                self.vx *= 0.72;
            } else {
                self.vy = 0.0;
                self.vx *= 0.6;
                if self.vx.abs() < 12.0 {
                    self.vx = 0.0;
                    self.airborne = false;
                }
            }
        }
        self.airborne
    }

    /// Resolves the current sprite frame and optional floating emotion bubble for `style`.
    pub fn current_frame_in_style(
        &self,
        style: PetStyle,
    ) -> (&'static [&'static str], Option<(Emotion, i32)>) {
        let bank = species_bank(self.species, style);
        let t = self.tick;
        match self.mood {
            PetMood::Idle => {
                if t % 36 == 35 {
                    (bank.blink, None)
                } else if (t / 6).is_multiple_of(2) {
                    (bank.idle0, None)
                } else {
                    (bank.idle1, None)
                }
            }
            PetMood::Walk { .. } => {
                if (t / 2).is_multiple_of(2) {
                    (bank.idle0, None)
                } else {
                    (bank.idle1, None)
                }
            }
            PetMood::Writing { .. } => {
                let frame = if (t / 2).is_multiple_of(2) {
                    bank.typing0
                } else {
                    bank.typing1
                };
                // The whale gently sprays water droplets while writing.
                let sym = matches!(self.species, PetSpecies::Whale).then_some((Emotion::Spout, 0));
                (frame, sym)
            }
            PetMood::Happy { emotion, .. } => {
                let bob = if (t / 2).is_multiple_of(2) { 0 } else { 1 };
                let frame = if bob == 0 { bank.happy0 } else { bank.happy1 };
                (frame, Some((emotion, bob)))
            }
            PetMood::Petting { .. } => {
                let bob = if (t / 3).is_multiple_of(2) { 0 } else { 1 };
                let frame = if bob == 0 { bank.pet0 } else { bank.pet1 };
                (frame, Some((Emotion::Heart, bob)))
            }
            PetMood::Feeding { .. } => {
                let bob = if (t / 3).is_multiple_of(2) { 0 } else { 1 };
                let frame = if bob == 0 { bank.feed0 } else { bank.feed1 };
                (frame, Some((Emotion::Heart, bob)))
            }
            PetMood::Dragging => {
                let frame = if (t / 2).is_multiple_of(2) {
                    bank.drag0
                } else {
                    bank.drag1
                };
                (frame, None)
            }
            PetMood::Yawn { .. } => (bank.yawn, None),
            PetMood::Sleep { .. } => {
                let bob = if (t / 3).is_multiple_of(2) { 1 } else { 0 };
                let frame = if bob == 1 { bank.sleep0 } else { bank.sleep1 };
                (frame, Some((Emotion::Zzz, bob)))
            }
            PetMood::Dormant => (bank.sleep0, None),
        }
    }

    /// Emits horizontal `PixelRun`s for this pet in the default `Mascot` style.
    pub fn render_runs(&self, dark_theme: bool) -> Vec<PixelRun> {
        self.render_runs_in_style(PetStyle::Mascot, dark_theme)
    }

    /// Emits horizontal `PixelRun`s for this pet (and any active emotion bubble) in the
    /// `PET_GRID_W 脳 (style.grid_height() + BUBBLE_ROWS)` logical canvas.
    pub fn render_runs_in_style(&self, style: PetStyle, dark_theme: bool) -> Vec<PixelRun> {
        let mut runs = Vec::with_capacity(112);
        let (frame, bubble) = self.current_frame_in_style(style);
        emit_sprite_runs(
            frame,
            0,
            BUBBLE_ROWS as i32,
            |ch| species_palette_rgba(self.species, ch, dark_theme),
            &mut runs,
        );
        if let Some((emotion, dy)) = bubble {
            let spout_alt = (self.tick / 2).is_multiple_of(2);
            match emotion {
                Emotion::Heart => emit_sprite_runs(
                    SYM_HEART,
                    5,
                    dy,
                    |ch| shared_palette_rgba(ch, dark_theme),
                    &mut runs,
                ),
                Emotion::Star => emit_sprite_runs(
                    SYM_STAR,
                    5,
                    dy,
                    |ch| shared_palette_rgba(ch, dark_theme),
                    &mut runs,
                ),
                Emotion::Sun => emit_sprite_runs(
                    SYM_SUN,
                    5,
                    dy,
                    |ch| shared_palette_rgba(ch, dark_theme),
                    &mut runs,
                ),
                Emotion::Spout => emit_sprite_runs(
                    if spout_alt { SYM_SPOUT_0 } else { SYM_SPOUT_1 },
                    4,
                    1,
                    |ch| shared_palette_rgba(ch, dark_theme),
                    &mut runs,
                ),
                Emotion::Frost => emit_sprite_runs(
                    SYM_FROST,
                    5,
                    dy,
                    |ch| shared_palette_rgba(ch, dark_theme),
                    &mut runs,
                ),
                Emotion::Note => emit_sprite_runs(
                    SYM_NOTE,
                    6,
                    dy,
                    |ch| shared_palette_rgba(ch, dark_theme),
                    &mut runs,
                ),
                Emotion::Bang => emit_sprite_runs(
                    SYM_BANG,
                    7,
                    dy,
                    |ch| shared_palette_rgba(ch, dark_theme),
                    &mut runs,
                ),
                Emotion::Zzz => emit_sprite_runs(
                    SYM_ZZZ,
                    12,
                    1 + dy,
                    |ch| shared_palette_rgba(ch, dark_theme),
                    &mut runs,
                ),
            }
        }
        runs
    }
}

/// Returns how many pets are stacked below `species` (0 = on the floor).
pub fn stack_depth(pets: &[PetState], species: PetSpecies) -> usize {
    let mut depth = 0;
    let mut cur = species;
    while depth < MAX_STACK_HEIGHT {
        let Some(host) = pets
            .iter()
            .find(|p| p.species == cur)
            .and_then(|p| p.stacked_on)
        else {
            break;
        };
        depth += 1;
        cur = host;
    }
    depth
}

/// Returns whether any pet in `pets` is currently sitting directly on top of `species`.
pub fn has_rider(pets: &[PetState], species: PetSpecies) -> bool {
    pets.iter().any(|p| p.stacked_on == Some(species))
}

/// Detaches `species` from any host below it, and drops any riders stacked above `species`
/// so they tumble gently to the floor with gravity (Option B).
pub fn detach_stack(pets: &mut [PetState], species: PetSpecies, now_ms: u64) {
    if let Some(pet) = pets.iter_mut().find(|p| p.species == species) {
        pet.stacked_on = None;
    }
    // Walk up the chain above `species` and release every rider above it into gravity.
    let mut released = vec![species];
    let mut idx = 0;
    while idx < released.len() {
        let base = released[idx];
        idx += 1;
        for pet in pets.iter_mut() {
            if pet.stacked_on == Some(base) {
                pet.stacked_on = None;
                pet.mood = PetMood::Idle;
                pet.last_activity_ms = now_ms;
                pet.airborne = pet.offset_y < -0.5;
                // Tiny horizontal scatter so a falling tower spreads playfully.
                let scatter = if (pet.species as usize).is_multiple_of(2) {
                    28.0
                } else {
                    -28.0
                };
                pet.vx = scatter;
                pet.vy = -40.0;
                released.push(pet.species);
            }
        }
    }
}

/// Attempts to snap a gently released `rider` onto the head of a nearby pet (up to `MAX_STACK_HEIGHT`).
/// Returns the host species if snapped.
pub fn try_snap_stack(
    pets: &mut [PetState],
    rider: PetSpecies,
    vx: f32,
    vy: f32,
    now_ms: u64,
) -> Option<PetSpecies> {
    try_snap_stack_for_style(pets, rider, vx, vy, now_ms, PetStyle::Mascot)
}

/// Style-aware variant of `try_snap_stack` using `style.stack_step_y()`.
pub fn try_snap_stack_for_style(
    pets: &mut [PetState],
    rider: PetSpecies,
    vx: f32,
    vy: f32,
    now_ms: u64,
    style: PetStyle,
) -> Option<PetSpecies> {
    if vx.abs() >= 180.0 || vy.abs() >= 180.0 {
        return None;
    }
    let step_y = style.stack_step_y();
    let (rx, ry) = pets
        .iter()
        .find(|p| p.species == rider)
        .map(|p| (p.offset_x, p.offset_y))?;

    let mut best: Option<(PetSpecies, f32, f32, f32)> = None;
    for cand in pets.iter() {
        if cand.species == rider
            || cand.airborne
            || matches!(cand.mood, PetMood::Dragging)
            || has_rider(pets, cand.species)
        {
            continue;
        }
        if stack_depth(pets, cand.species) + 1 >= MAX_STACK_HEIGHT {
            continue;
        }
        let dx = (rx - cand.offset_x).abs();
        let above_head = ry <= cand.offset_y - 8.0 && ry >= cand.offset_y - step_y - 36.0;
        if dx <= 30.0 && above_head {
            let score = dx + (ry - (cand.offset_y - step_y)).abs() * 0.5;
            if best.is_none_or(|(_, _, _, best_score)| score < best_score) {
                best = Some((cand.species, cand.offset_x, cand.offset_y, score));
            }
        }
    }

    let (host, hx, hy, _) = best?;
    if let Some(p) = pets.iter_mut().find(|p| p.species == rider) {
        p.stacked_on = Some(host);
        p.offset_x = hx;
        p.offset_y = hy - step_y;
        p.vx = 0.0;
        p.vy = 0.0;
        p.airborne = false;
        p.mood = PetMood::Happy {
            until_ms: now_ms.saturating_add(800),
            emotion: p.species.celebration_emotion(),
        };
    }
    if let Some(h) = pets.iter_mut().find(|p| p.species == host)
        && !matches!(h.mood, PetMood::Sleep { .. } | PetMood::Dormant)
    {
        h.mood = PetMood::Happy {
            until_ms: now_ms.saturating_add(700),
            emotion: Emotion::Heart,
        };
    }
    Some(host)
}

/// Keeps stacked riders aligned directly above their host pet.
pub fn sync_stack_positions(pets: &mut [PetState]) {
    sync_stack_positions_for_style(pets, PetStyle::Mascot);
}

/// Style-aware variant of `sync_stack_positions` using `style.stack_step_y()`.
pub fn sync_stack_positions_for_style(pets: &mut [PetState], style: PetStyle) {
    let step_y = style.stack_step_y();
    for _ in 0..MAX_STACK_HEIGHT {
        let positions: Vec<(PetSpecies, f32, f32)> = pets
            .iter()
            .map(|p| (p.species, p.offset_x, p.offset_y))
            .collect();
        for pet in pets.iter_mut() {
            if let Some(host) = pet.stacked_on {
                if let Some(&(_, hx, hy)) = positions.iter().find(|&&(sp, _, _)| sp == host) {
                    pet.offset_x = hx;
                    pet.offset_y = hy - step_y;
                } else {
                    pet.stacked_on = None;
                    pet.airborne = pet.offset_y < -0.5;
                }
            }
        }
    }
}

/// Synchronizes perched pets with the latest visible document ledges and applies gentle
/// scroll-inertia physics.
///
/// `scroll_dy` is the change in content Y offset since the previous sync (positive when content
/// moves downward on screen, negative when scrolling down so content moves upward).
/// Returns `true` if any pet changed state or became airborne.
pub fn sync_perches(
    pets: &mut [PetState],
    ledges: &[PerchLedge],
    scroll_dy: f32,
    dt_secs: f32,
    roam_enabled: bool,
) -> bool {
    let mut changed = false;
    let dt = dt_secs.clamp(0.012, 0.25);
    let scroll_vel = scroll_dy / dt;

    for pet in pets.iter_mut() {
        if matches!(pet.mood, PetMood::Dragging) || pet.stacked_on.is_some() {
            continue;
        }
        let Some(perch_id) = pet.perch_id else {
            continue;
        };
        if !roam_enabled {
            pet.perch_id = None;
            pet.ignore_perch_id = Some(perch_id);
            pet.perch_until_ms = 0;
            pet.airborne = true;
            pet.vy = -120.0;
            changed = true;
            continue;
        }
        let Some(ledge) = ledges.iter().find(|l| l.id == perch_id) else {
            // The block scrolled out of the safe viewport, was deleted, or is being edited:
            // hop cleanly off and fall back to the bottom rail.
            pet.perch_id = None;
            pet.ignore_perch_id = Some(perch_id);
            pet.perch_until_ms = 0;
            pet.airborne = true;
            pet.vy = -170.0;
            if matches!(pet.mood, PetMood::Walk { .. }) {
                pet.mood = PetMood::Idle;
            }
            changed = true;
            continue;
        };

        let clamped_x = pet.offset_x.clamp(ledge.left_x, ledge.right_x);
        if (clamped_x - pet.offset_x).abs() > 0.25 {
            pet.offset_x = clamped_x;
            changed = true;
        }

        if scroll_vel.abs() > SCROLL_HOP_THRESHOLD_PX_S {
            // Fast scroll: gentle inertia hop proportional to excess scroll speed.
            let excess = scroll_vel.abs() - SCROLL_HOP_THRESHOLD_PX_S;
            let hop_vy = -(excess * 0.12).clamp(65.0, 210.0);
            pet.offset_y = ledge.y - 2.0;
            pet.vy = hop_vy;
            pet.airborne = true;
            pet.perch_id = None;
            if matches!(pet.mood, PetMood::Walk { .. }) {
                pet.mood = PetMood::Idle;
            }
            changed = true;
        } else if (pet.offset_y - ledge.y).abs() > 0.25 {
            // Gentle scroll or layout reflow: stay glued smoothly to the ledge top.
            pet.offset_y = ledge.y;
            changed = true;
        }
    }
    changed
}

/// Steps autonomous strolling, multi-pet encounters, and (when `roam_enabled`) occasional
/// parabolic jumps onto visible document block ledges and hops back to the bottom rail.
pub fn step_roster_ecology_with_ledges(
    pets: &mut [PetState],
    dt_secs: f32,
    now_ms: u64,
    max_travel_x: f32,
    max_lift_y: f32,
    ledges: &[PerchLedge],
    roam_enabled: bool,
) {
    let dt = dt_secs.clamp(0.001, 0.25);
    let lo_x = -max_travel_x.max(0.0);
    let ceiling = max_lift_y.max(MAX_LIFT_PX);

    let ledge_occupancy = |pets: &[PetState], id: u64| -> usize {
        pets.iter().filter(|p| p.perch_id == Some(id)).count()
    };

    // 1. Trigger occasional short strolls and autonomous perch jumps / dismounts.
    let locked_hosts: Vec<PetSpecies> = pets.iter().filter_map(|p| p.stacked_on).collect();
    for idx in 0..pets.len() {
        let in_tower = pets[idx].stacked_on.is_some() || locked_hosts.contains(&pets[idx].species);
        if in_tower || pets[idx].airborne {
            if matches!(pets[idx].mood, PetMood::Walk { .. }) {
                pets[idx].mood = PetMood::Idle;
            }
            continue;
        }

        let perch_ledge = pets[idx]
            .perch_id
            .and_then(|id| ledges.iter().find(|l| l.id == id).copied());
        let (walk_lo, walk_hi) = match perch_ledge {
            Some(l) => (l.left_x, l.right_x),
            None => (lo_x, 0.0),
        };
        let walk_span = (walk_hi - walk_lo).max(0.0);

        let awake_window =
            now_ms.saturating_sub(pets[idx].last_activity_ms) < DOZE_AFTER_MS.saturating_sub(4_000);

        // 1a. Autonomous dismount after spending time on a ledge.
        if let Some(ledge) = perch_ledge
            && awake_window
            && pets[idx].perch_until_ms > 0
            && now_ms >= pets[idx].perch_until_ms
            && matches!(pets[idx].mood, PetMood::Idle | PetMood::Walk { .. })
        {
            let hash = pets[idx]
                .tick
                .wrapping_mul(29)
                .wrapping_add(pets[idx].species as u64 * 13);
            let dir = if hash.is_multiple_of(2) { -1.0 } else { 1.0 };
            let cooldown = 18_000 + (hash % 15) * 1_000;
            pets[idx].perch_id = None;
            pets[idx].ignore_perch_id = Some(ledge.id);
            pets[idx].perch_until_ms = 0;
            pets[idx].next_perch_ms = now_ms.saturating_add(cooldown);
            pets[idx].airborne = true;
            pets[idx].vy = -150.0;
            pets[idx].vx = dir * 85.0;
            pets[idx].mood = PetMood::Idle;
            continue;
        }

        // 1b. Autonomous jump from the bottom rail onto a visible ledge.
        if roam_enabled
            && perch_ledge.is_none()
            && !ledges.is_empty()
            && awake_window
            && matches!(pets[idx].mood, PetMood::Idle)
            && now_ms >= pets[idx].next_perch_ms
        {
            let hash = pets[idx]
                .tick
                .wrapping_mul(37)
                .wrapping_add(pets[idx].species as u64 * 23);
            let candidates: Vec<PerchLedge> = ledges
                .iter()
                .copied()
                .filter(|l| {
                    l.y < -28.0
                        && -l.y <= ceiling - 8.0
                        && ledge_occupancy(pets, l.id) < MAX_PETS_PER_LEDGE
                })
                .collect();
            if !candidates.is_empty() {
                let target = candidates[(hash as usize) % candidates.len()];
                let frac = 0.25 + ((hash % 6) as f32 / 10.0);
                let target_x = target.left_x + (target.right_x - target.left_x) * frac;
                let dx = target_x - pets[idx].offset_x;
                let height = (-target.y).max(24.0);
                let desired_apex = (32.0 + (dx.abs() - 220.0).max(0.0) * 0.22).min(180.0);
                let apex_extra = desired_apex.min((ceiling - height - 2.0).max(6.0));
                let vy_cont = -(2.0 * GRAVITY * (height + apex_extra)).sqrt();
                let t_up = -vy_cont / GRAVITY;
                let t_down = (2.0 * apex_extra / GRAVITY).sqrt();
                let t_total = (t_up + t_down).max(0.15);
                // Shift initial vy by half a 60fps gravity step so symplectic Euler hits the exact
                // continuous apex and flight time.
                let vy = vy_cont - 0.5 * GRAVITY * (1.0 / 60.0);
                let vx = dx / t_total;

                let stay_ms = 22_000 + (hash % 14) * 1_000;
                pets[idx].vx = vx;
                pets[idx].vy = vy;
                pets[idx].airborne = true;
                pets[idx].perch_jump = true;
                pets[idx].ignore_perch_id = None;
                pets[idx].perch_until_ms = now_ms.saturating_add(stay_ms);
                pets[idx].next_perch_ms = now_ms.saturating_add(stay_ms + 18_000);
                pets[idx].mood = PetMood::Happy {
                    until_ms: now_ms.saturating_add(650),
                    emotion: Emotion::Star,
                };
                continue;
            }
            pets[idx].next_perch_ms = now_ms.saturating_add(8_000);
        }

        // 1c. Gentle strolling within the current surface (bottom rail or perched ledge).
        let pet = &mut pets[idx];
        match pet.mood {
            PetMood::Idle => {
                if awake_window && now_ms >= pet.next_stroll_ms && walk_span > 32.0 {
                    let hash = pet
                        .tick
                        .wrapping_mul(31)
                        .wrapping_add(pet.species as u64 * 17);
                    let mut dir: i8 = if hash.is_multiple_of(2) { -1 } else { 1 };
                    if pet.offset_x <= walk_lo + 16.0 {
                        dir = 1;
                    } else if pet.offset_x >= walk_hi - 16.0 {
                        dir = -1;
                    }
                    let dur_ms = 1_600 + (hash % 5) * 250;
                    let cooldown_ms = 12_000 + (hash % 9) * 1_000;
                    pet.mood = PetMood::Walk {
                        until_ms: now_ms.saturating_add(dur_ms),
                        dir,
                    };
                    pet.next_stroll_ms = now_ms.saturating_add(dur_ms + cooldown_ms);
                }
            }
            PetMood::Walk { until_ms, mut dir } => {
                pet.offset_x += (dir as f32) * WALK_SPEED_PX_S * dt;
                if pet.offset_x <= walk_lo {
                    pet.offset_x = walk_lo;
                    dir = 1;
                    pet.mood = PetMood::Walk { until_ms, dir };
                } else if pet.offset_x >= walk_hi {
                    pet.offset_x = walk_hi;
                    dir = -1;
                    pet.mood = PetMood::Walk { until_ms, dir };
                }
            }
            _ => {}
        }
    }

    // 2. Check close encounters between free grounded pets sharing the same surface.
    let len = pets.len();
    for i in 0..len {
        for j in (i + 1)..len {
            let (left, right) = pets.split_at_mut(j);
            let a = &mut left[i];
            let b = &mut right[0];

            let a_free = !a.airborne
                && a.stacked_on.is_none()
                && !matches!(
                    a.mood,
                    PetMood::Dragging
                        | PetMood::Sleep { .. }
                        | PetMood::Dormant
                        | PetMood::Yawn { .. }
                );
            let b_free = !b.airborne
                && b.stacked_on.is_none()
                && !matches!(
                    b.mood,
                    PetMood::Dragging
                        | PetMood::Sleep { .. }
                        | PetMood::Dormant
                        | PetMood::Yawn { .. }
                );
            if !a_free
                || !b_free
                || a.perch_id != b.perch_id
                || (a.offset_y - b.offset_y).abs() > 6.0
            {
                continue;
            }
            if now_ms < a.encounter_cooldown_until_ms || now_ms < b.encounter_cooldown_until_ms {
                continue;
            }
            let a_walk = matches!(a.mood, PetMood::Walk { .. });
            let b_walk = matches!(b.mood, PetMood::Walk { .. });
            if !a_walk && !b_walk {
                continue;
            }
            if (a.offset_x - b.offset_x).abs() > 42.0 {
                continue;
            }

            let (surf_lo, surf_hi) = a
                .perch_id
                .and_then(|id| ledges.iter().find(|l| l.id == id))
                .map_or((lo_x, 0.0), |l| (l.left_x, l.right_x));
            let sign = if a.offset_x <= b.offset_x { -1.0 } else { 1.0 };
            a.encounter_cooldown_until_ms = now_ms.saturating_add(ENCOUNTER_COOLDOWN_MS);
            b.encounter_cooldown_until_ms = now_ms.saturating_add(ENCOUNTER_COOLDOWN_MS);

            if a_walk && b_walk {
                a.offset_x = (a.offset_x + sign * 6.0).clamp(surf_lo, surf_hi);
                b.offset_x = (b.offset_x - sign * 6.0).clamp(surf_lo, surf_hi);
                a.mood = PetMood::Happy {
                    until_ms: now_ms.saturating_add(850),
                    emotion: Emotion::Bang,
                };
                b.mood = PetMood::Happy {
                    until_ms: now_ms.saturating_add(850),
                    emotion: Emotion::Star,
                };
            } else {
                a.mood = PetMood::Happy {
                    until_ms: now_ms.saturating_add(800),
                    emotion: Emotion::Note,
                };
                b.mood = PetMood::Happy {
                    until_ms: now_ms.saturating_add(800),
                    emotion: Emotion::Heart,
                };
            }
        }
    }
}

/// Steps autonomous gentle strolling and multi-pet bump/greet encounters.
/// Never resets `last_activity_ms`, so pets still enter `0 fps` `Dormant` cleanly when idle.
pub fn step_roster_ecology(pets: &mut [PetState], dt_secs: f32, now_ms: u64, max_travel_x: f32) {
    let dt = dt_secs.clamp(0.001, 0.25);
    let lo_x = -max_travel_x.max(0.0);

    // 1. Trigger occasional short strolls for free, grounded, awake Idle pets.
    let locked_hosts: Vec<PetSpecies> = pets.iter().filter_map(|p| p.stacked_on).collect();
    for pet in pets.iter_mut() {
        let in_tower = pet.stacked_on.is_some() || locked_hosts.contains(&pet.species);
        if in_tower || pet.airborne {
            if matches!(pet.mood, PetMood::Walk { .. }) {
                pet.mood = PetMood::Idle;
            }
            continue;
        }
        match pet.mood {
            PetMood::Idle => {
                let awake_window = now_ms.saturating_sub(pet.last_activity_ms)
                    < DOZE_AFTER_MS.saturating_sub(4_000);
                if awake_window && now_ms >= pet.next_stroll_ms && max_travel_x > 60.0 {
                    // Deterministic pseudo-random direction and duration (1.6s鈥?.6s).
                    let hash = pet
                        .tick
                        .wrapping_mul(31)
                        .wrapping_add(pet.species as u64 * 17);
                    let mut dir: i8 = if hash.is_multiple_of(2) { -1 } else { 1 };
                    if pet.offset_x <= lo_x + 24.0 {
                        dir = 1;
                    } else if pet.offset_x >= -24.0 {
                        dir = -1;
                    }
                    let dur_ms = 1_600 + (hash % 5) * 250;
                    let cooldown_ms = 12_000 + (hash % 9) * 1_000;
                    pet.mood = PetMood::Walk {
                        until_ms: now_ms.saturating_add(dur_ms),
                        dir,
                    };
                    pet.next_stroll_ms = now_ms.saturating_add(dur_ms + cooldown_ms);
                }
            }
            PetMood::Walk { until_ms, mut dir } => {
                pet.offset_x += (dir as f32) * WALK_SPEED_PX_S * dt;
                if pet.offset_x <= lo_x {
                    pet.offset_x = lo_x;
                    dir = 1;
                    pet.mood = PetMood::Walk { until_ms, dir };
                } else if pet.offset_x >= 0.0 {
                    pet.offset_x = 0.0;
                    dir = -1;
                    pet.mood = PetMood::Walk { until_ms, dir };
                }
            }
            _ => {}
        }
    }

    // 2. Check close encounters between free grounded pets.
    let len = pets.len();
    for i in 0..len {
        for j in (i + 1)..len {
            let (left, right) = pets.split_at_mut(j);
            let a = &mut left[i];
            let b = &mut right[0];

            let a_free = !a.airborne
                && a.stacked_on.is_none()
                && a.offset_y == 0.0
                && !matches!(
                    a.mood,
                    PetMood::Dragging
                        | PetMood::Sleep { .. }
                        | PetMood::Dormant
                        | PetMood::Yawn { .. }
                );
            let b_free = !b.airborne
                && b.stacked_on.is_none()
                && b.offset_y == 0.0
                && !matches!(
                    b.mood,
                    PetMood::Dragging
                        | PetMood::Sleep { .. }
                        | PetMood::Dormant
                        | PetMood::Yawn { .. }
                );
            if !a_free || !b_free {
                continue;
            }
            if now_ms < a.encounter_cooldown_until_ms || now_ms < b.encounter_cooldown_until_ms {
                continue;
            }
            let a_walk = matches!(a.mood, PetMood::Walk { .. });
            let b_walk = matches!(b.mood, PetMood::Walk { .. });
            if !a_walk && !b_walk {
                continue;
            }
            if (a.offset_x - b.offset_x).abs() > 42.0 {
                continue;
            }

            let sign = if a.offset_x <= b.offset_x { -1.0 } else { 1.0 };
            a.encounter_cooldown_until_ms = now_ms.saturating_add(ENCOUNTER_COOLDOWN_MS);
            b.encounter_cooldown_until_ms = now_ms.saturating_add(ENCOUNTER_COOLDOWN_MS);

            if a_walk && b_walk {
                // Gentle bump! Push slightly apart and show `!` + star.
                a.offset_x = (a.offset_x + sign * 6.0).clamp(lo_x, 0.0);
                b.offset_x = (b.offset_x - sign * 6.0).clamp(lo_x, 0.0);
                a.mood = PetMood::Happy {
                    until_ms: now_ms.saturating_add(850),
                    emotion: Emotion::Bang,
                };
                b.mood = PetMood::Happy {
                    until_ms: now_ms.saturating_add(850),
                    emotion: Emotion::Star,
                };
            } else {
                // Friendly greet as one walks past the other!
                a.mood = PetMood::Happy {
                    until_ms: now_ms.saturating_add(800),
                    emotion: Emotion::Note,
                };
                b.mood = PetMood::Happy {
                    until_ms: now_ms.saturating_add(800),
                    emotion: Emotion::Heart,
                };
            }
        }
    }
}

/// Emits horizontal `PixelRun`s for a habitat prop (`PROP_GRID_W 脳 PROP_GRID_H`).
pub fn render_prop_runs(
    prop: HabitatProp,
    state: PropState,
    tick: u64,
    now_ms: u64,
    dark_theme: bool,
) -> Vec<PixelRun> {
    let mut runs = Vec::with_capacity(40);
    let reacting = state.is_reacting(now_ms);
    let rows = match prop {
        HabitatProp::Coffee => {
            let fast_alt = if reacting {
                (tick / 2).is_multiple_of(2)
            } else {
                (tick / 5).is_multiple_of(2)
            };
            if reacting && fast_alt {
                PROP_COFFEE_BURST
            } else if fast_alt {
                PROP_COFFEE_0
            } else {
                PROP_COFFEE_1
            }
        }
        HabitatProp::Books => {
            if reacting && (tick / 2).is_multiple_of(2) {
                PROP_BOOKS_ACTIVE
            } else {
                PROP_BOOKS
            }
        }
        HabitatProp::Plant => {
            if reacting {
                PROP_PLANT_ACTIVE
            } else {
                PROP_PLANT
            }
        }
        HabitatProp::Lamp => {
            if !state.lamp_on {
                PROP_LAMP_OFF
            } else if (tick / 6).is_multiple_of(2) {
                PROP_LAMP_0
            } else {
                PROP_LAMP_1
            }
        }
    };
    emit_sprite_runs(
        rows,
        0,
        0,
        |ch| shared_palette_rgba(ch, dark_theme),
        &mut runs,
    );
    runs
}

/// Shared palette for emotion symbols and habitat props.
pub fn shared_palette_rgba(ch: u8, dark_theme: bool) -> Option<u32> {
    Some(match ch {
        b'w' => 0xf8fa_fcff,
        b's' => 0x8be9_fdff,
        b'c' => 0x38bd_f8ff,
        b'a' => 0xa5b4_fcff,
        b'r' => 0xf43f_5eff,
        b'y' => 0xf7d5_77ff,
        b'k' => {
            if dark_theme {
                0x94a3_b8ff
            } else {
                0x6474_8bff
            }
        }
        b'h' => {
            if dark_theme {
                0x0000_0066
            } else {
                0x0f17_2a24
            }
        }
        b'm' => {
            if dark_theme {
                0x94a3_b888
            } else {
                0x6474_8b77
            }
        }
        b'n' => 0x8b5e_3cff,
        b'g' => 0x52b7_88ff,
        b'G' => 0x2d6a_4fff,
        b't' => 0xcbd5_e1ff,
        b'T' => 0x94a3_b8ff,
        b'B' => 0x5b8f_b9ff,
        b'b' => 0x3b6a_91ff,
        b'P' => 0xd977_57ff,
        b'p' => 0xb453_34ff,
        b'V' => 0xfff3_c4ff,
        b'z' => 0x4755_69ff,
        _ => return None,
    })
}

/// Per-species palette lookup returning packed `0xRRGGBBAA`.
pub fn species_palette_rgba(species: PetSpecies, ch: u8, dark_theme: bool) -> Option<u32> {
    if ch == b'h' {
        return shared_palette_rgba(b'h', dark_theme);
    }
    match species {
        PetSpecies::Gemini => Some(match ch {
            b'a' => 0x6f84_ffff, // periwinkle-blue top fur/hair
            b'b' => 0x9c78_f7ff, // mid violet fur/hair
            b'c' => 0xe697_ffff, // pastel lavender-pink lower fur/hair
            b'd' => 0x4f5a_c4ff, // deep periwinkle ear/shade
            b'e' => 0xf9a8_d4ff, // pink inner ear & happy blush
            b'f' => 0xfff0_e6ff, // chibi skin & 2px hands
            b'L' => 0xec29_7bff, // left eye: ruby pink
            b'R' => 0xf59e_0bff, // right eye: golden amber
            b'n' => 0x2723_56ff, // chibi midnight navy top
            b'v' => 0x7c5c_e6ff, // chibi violet ribbon & 2px shoes
            b'w' => 0xf8fa_fcff, // white muzzle, belly, skirt & star core
            b's' => 0x8be9_fdff, // crystal star cyan glow
            b'y' => 0xf7d5_77ff, // starlight treat / quill gold
            _ => return None,
        }),
        PetSpecies::Claude => Some(match ch {
            b'o' => 0xe07a_52ff, // warm terracotta orange crab / hair
            b'l' => 0xf69d_56ff, // chibi warm apricot highlight
            b's' => 0xbf5b_37ff, // shaded terracotta claws/hair
            b'f' => 0xfff0_e6ff, // chibi skin & 2px hands
            b'w' => 0xfbf5_ecff, // parchment ivory daisy / dress / boots
            b'k' => 0x2e26_23ff, // espresso charcoal ribbon / corset
            b'e' => 0xf9a8_a0ff, // soft peach blush
            b'y' => 0xf6c4_53ff, // sunburst gold daisy center / book emblem
            b'b' => 0x6e2c_26ff, // burgundy leather notebook
            b'E' => 0x1e19_16ff, // crisp dark eyes (mascot crab)
            b'A' => 0xc45b_0cff, // warm amber-gold eyes (chibi)
            _ => return None,
        }),
        PetSpecies::Whale => Some(match ch {
            b'b' => 0x3b68_d6ff, // rich ocean-cobalt blue whale / hair
            b'd' => 0x2338_75ff, // deep navy tail / dress / fin-ears / shoes
            b'l' => 0x6fa8_ffff, // sky-blue wave highlight & bow
            b'i' => 0x1d4e_d8ff, // bright sapphire blue eyes (chibi)
            b'f' => 0xffef_e3ff, // warm skin & 2px hands
            b'w' => 0xf8fa_fcff, // crisp white belly / maid frill & apron
            b's' => 0xcfe2_ffff, // soft ice-blue underside
            b'E' => 0x1318_26ff, // crisp dark eyes (mascot whale)
            b'e' => 0xfda4_afff, // soft pink blush
            b'y' => 0xf7d5_77ff, // snack biscuit gold
            _ => return None,
        }),
        PetSpecies::Gpt => Some(match ch {
            b'w' => 0xf4f5_fcff, // frost white hair / dress & ahoge
            b'l' => 0xdadc_f2ff, // soft silver-lavender dragon body/hair
            b's' => 0x9ca1_ccff, // lavender-silver wings, horns & shoes
            b'd' => 0x6f75_a8ff, // deeper silver-violet accents
            b'f' => 0xfff0_e6ff, // chibi skin & 2px hands
            b'v' => 0x7c6c_f0ff, // violet dragon eyes
            b'p' => 0xf5b8_d8ff, // soft blush
            b'y' => 0xf7d5_77ff, // golden snack
            _ => return None,
        }),
        PetSpecies::Roxy => Some(match ch {
            b'k' => 0x2b2e_38ff, // dark charcoal witch hat & skirt hem
            b'g' => 0x464a_58ff, // slate hat highlight & inner dress
            b'm' => 0xd8cf_bcff, // warm cream-silver hat band, clasps & staff
            b'b' => 0x5a79_ccff, // signature periwinkle-blue hair & twin braids
            b'd' => 0x3d54_9eff, // deeper indigo hair shade & braid ribbons
            b'f' => 0xfff0_e4ff, // fair skin & 2px hands
            b'E' => 0x465b_a8ff, // calm blue-violet eyes
            b'e' => 0xf7a8_b8ff, // soft pink blush
            b'c' => 0x9c7e_5eff, // brown travel cape / cloak
            b'w' => 0xf2f4_f8ff, // white mage robe & white boots
            b's' => 0x68c4_ffff, // glowing water-magic crystal on staff
            b'y' => 0xf7d5_77ff, // golden snack treat
            _ => return None,
        }),
        PetSpecies::Eris => Some(match ch {
            b'r' => 0xc933_2bff, // vivid crimson hair main
            b'l' => 0xe858_44ff, // bright vermilion hair highlight
            b'd' => 0x871c_19ff, // deep crimson hair shadow & tips
            b'k' => 0x2620_24ff, // black headband, collar ribbon & Mary Jane shoes
            b's' => 0x4637_39ff, // dark brownish-charcoal skirt
            b'w' => 0xf5f2_efff, // white jacket/blouse & wildcat chest fluff
            b'f' => 0xfde8_d8ff, // warm fair skin & 2px hands
            b'e' => 0xb81d_2aff, // fierce ruby-crimson eyes
            b'p' => 0xf497_9cff, // cheek blush
            b'g' => 0xe5c1_58ff, // gold ribbon clasp & golden snack treat
            _ => return None,
        }),
        PetSpecies::Sylphy => Some(match ch {
            b'w' => 0xe8e5_dfff, // warm silver-white hair main
            b'l' => 0xfaf8_f4ff, // bright cream-white highlight & tunic
            b's' => 0xb8b2_a8ff, // warm silver-gray hair shadow
            b'k' => 0x342e_32ff, // dark charcoal turtleneck & diamond clasp
            b'b' => 0x7b58_40ff, // warm braided brown waist belt & boots
            b'f' => 0xfde8_d6ff, // fair warm skin, pointed elf ears & 2px hands
            b'e' => 0xa63e_46ff, // gentle muted crimson eyes
            b'p' => 0xf4a2_a8ff, // soft blush
            b'g' => 0xe5c1_58ff, // golden snack treat
            _ => return None,
        }),
    }
}

/// Converts a row-based pixel sprite into merged horizontal `PixelRun`s.
fn emit_sprite_runs(
    rows: &[&str],
    ox: i32,
    oy: i32,
    color_of: impl Fn(u8) -> Option<u32>,
    out: &mut Vec<PixelRun>,
) {
    for (ry, row) in rows.iter().enumerate() {
        let bytes = row.as_bytes();
        let mut rx = 0;
        while rx < bytes.len() {
            let Some(rgba) = color_of(bytes[rx]) else {
                rx += 1;
                continue;
            };
            let start = rx;
            rx += 1;
            while rx < bytes.len() && color_of(bytes[rx]) == Some(rgba) {
                rx += 1;
            }
            out.push(PixelRun {
                x: ox + start as i32,
                y: oy + ry as i32,
                len: rx - start,
                rgba,
            });
        }
    }
}

struct SpriteBank {
    idle0: &'static [&'static str],
    idle1: &'static [&'static str],
    blink: &'static [&'static str],
    typing0: &'static [&'static str],
    typing1: &'static [&'static str],
    happy0: &'static [&'static str],
    happy1: &'static [&'static str],
    pet0: &'static [&'static str],
    pet1: &'static [&'static str],
    feed0: &'static [&'static str],
    feed1: &'static [&'static str],
    drag0: &'static [&'static str],
    drag1: &'static [&'static str],
    yawn: &'static [&'static str],
    sleep0: &'static [&'static str],
    sleep1: &'static [&'static str],
}

fn species_bank(species: PetSpecies, style: PetStyle) -> &'static SpriteBank {
    match (style, species) {
        (PetStyle::Mascot, PetSpecies::Gemini) => &BANK_GEMINI,
        (PetStyle::Mascot, PetSpecies::Claude) => &BANK_CLAUDE,
        (PetStyle::Mascot, PetSpecies::Whale) => &BANK_WHALE,
        (PetStyle::Mascot, PetSpecies::Gpt) => &BANK_GPT,
        (PetStyle::Mascot, PetSpecies::Roxy) => &BANK_ROXY,
        (PetStyle::Mascot, PetSpecies::Eris) => &BANK_ERIS,
        (PetStyle::Mascot, PetSpecies::Sylphy) => &BANK_SYLPHY,
        (PetStyle::Chibi, PetSpecies::Gemini) => &CHIBI_GEMINI,
        (PetStyle::Chibi, PetSpecies::Claude) => &CHIBI_CLAUDE,
        (PetStyle::Chibi, PetSpecies::Whale) => &CHIBI_WHALE,
        (PetStyle::Chibi, PetSpecies::Gpt) => &CHIBI_GPT,
        (PetStyle::Chibi, PetSpecies::Roxy) => &CHIBI_ROXY,
        (PetStyle::Chibi, PetSpecies::Eris) => &CHIBI_ERIS,
        (PetStyle::Chibi, PetSpecies::Sylphy) => &CHIBI_SYLPHY,
    }
}

// ---------------------------------------------------------------------------
// 1. Gemini (C1 Starlight Cat 路 No Bow Clean Version) 鈥?16脳12
// ---------------------------------------------------------------------------

const BANK_GEMINI: SpriteBank = SpriteBank {
    idle0: &[
        ".......a........",
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..aaLaaaaaaRaa..",
        "..baLbbwwbbRab..",
        "..bbbbwwwwbbbb.a",
        "..bcccwwwwcccbab",
        "..ccccwwwwccccbc",
        "...cccccccccc.c.",
        "...ww......ww...",
        "..hhhhhhhhhhhh..",
    ],
    idle1: &[
        "................",
        ".......a........",
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..aaLaaaaaaRaa..",
        "..baLbbwwbbRab.a",
        "..bbbbwwwwbbbbab",
        "..bcccwwwwccccbc",
        "...cccccccccc.c.",
        "...ww......ww...",
        "..hhhhhhhhhhhh..",
    ],
    blink: &[
        ".......a........",
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..aaaaaaaaaaaa..",
        "..baddbwwbddab..",
        "..bbbbwwwwbbbb.a",
        "..bcccwwwwcccbab",
        "..ccccwwwwccccbc",
        "...cccccccccc.c.",
        "...ww......ww...",
        "..hhhhhhhhhhhh..",
    ],
    typing0: &[
        ".......a........",
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..aaLaaaaaaRaa..",
        "..baLbbwwbbRab..",
        "..bbbbwwwwbbbb.a",
        "..wcccwwwwcccbab",
        "..ccccwwwwccccbc",
        "...ww.cccc.ww.c.",
        "....ww....ww....",
        "..hhhhhhhhhhhh..",
    ],
    typing1: &[
        "................",
        ".......a........",
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..aaLaaaaaaRaa..",
        "..baLbbwwbbRaba.",
        "..bbbbwwwwbbbbab",
        "..bcccwwwwccccbc",
        "...cccccccccc.c.",
        "..ww........ww..",
        "..hhhhhhhhhhhh..",
    ],
    happy0: &[
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..aaLaaaaaaRaa..",
        "..beabbwwbbabe.a",
        ".wbbbbwwwwbbbbab",
        "..bcccwwwwccccbc",
        "..ccccwwwwcccc.c",
        "...cccccccccc...",
        "...ww......ww...",
        "................",
        "..hhhhhhhhhhhh..",
    ],
    happy1: &[
        ".......a........",
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..aaLaaaaaaRaa..",
        "..beabbwwbbabe..",
        "..bbbbwwwwbbbb.a",
        "..bcccwwwwcccbab",
        "..ccccwwwwccccbc",
        "...ww......ww...",
        "...ww......ww...",
        ".hhhhhhhhhhhhhh.",
    ],
    pet0: &[
        "................",
        ".......a........",
        "..da........ad..",
        ".ddaeaaaaaaawdd.",
        ".daaaaaaaaaaswd.",
        ".beddbbwwbddeb..",
        ".bbbbbwwwwbbbb.a",
        "..bcccwwwwcccbab",
        "..ccccwwwwccccbc",
        "...cccccccccc.c.",
        "...ww......ww...",
        ".hhhhhhhhhhhhhh.",
    ],
    pet1: &[
        "................",
        ".......a........",
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..beddbwwbddeb.a",
        "..bbbbwwwwbbbbab",
        "..bcccwwwwccccbc",
        "..ccccwwwwcccc.c",
        "...cccccccccc...",
        "...ww......ww...",
        "..hhhhhhhhhhhh..",
    ],
    feed0: &[
        ".......a........",
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..aaLaaaaaaRaa..",
        "..beLbbwwbbReb..",
        "..bbbbwwwwbbby.a",
        "..bcccwwwwccyyyb",
        "..ccccwwwwcccybc",
        "...cccccccccc.c.",
        "...ww......ww...",
        "..hhhhhhhhhhhh..",
    ],
    feed1: &[
        "................",
        ".......a........",
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..beddbwwbddeb..",
        "..bbbbwwwwbbby.a",
        "..bcccwwwwcccyab",
        "..ccccwwwwccccbc",
        "...cccccccccc.c.",
        "...ww......ww...",
        "..hhhhhhhhhhhh..",
    ],
    drag0: &[
        ".......a........",
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..aaLaaaaaaRaa..",
        "..baLbbwwbbRab..",
        "..bbbbwwwwbbbb..",
        "..bcccwwwwcccb.a",
        "..ccccwwwwccccab",
        "...ww......ww.bc",
        "...ww......ww.c.",
        "................",
    ],
    drag1: &[
        ".......a........",
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..aaLaaaaaaRaa..",
        "..baLbbwwbbRab..",
        "..bbbbwwwwbbbb..",
        "..bcccwwwwcccba.",
        "..ccccwwwwccccbc",
        "..ww........wwc.",
        "..ww........ww..",
        "................",
    ],
    yawn: &[
        "................",
        ".......a........",
        "..da........ad..",
        "..daeaaaaaaawd..",
        "..daaaaaaaaasw..",
        "..baddbeebddab..",
        "..bbbbbeebbbbb.a",
        "..bcccwwwwcccbab",
        "..ccccwwwwccccbc",
        "...cccccccccc.c.",
        "...ww......ww...",
        "..hhhhhhhhhhhh..",
    ],
    sleep0: &[
        "................",
        "................",
        "................",
        "..da........ad..",
        "..daeaaaaaaawd..",
        ".daaaaaaaaaaswd.",
        ".baddbbwwbbddab.",
        ".bbbbbwwwwbbbbb.",
        ".bccccwwwwccccba",
        "..ccccccccccccbc",
        "..wwww....wwwwc.",
        ".hhhhhhhhhhhhhh.",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        "................",
        "..da........ad..",
        ".ddaeaaaaaaaswd.",
        ".baddbbwwbbddab.",
        ".bbbbbwwwwbbbbb.",
        ".bccccwwwwccccba",
        "..ccccccccccccbc",
        "..wwww....wwwwc.",
        ".hhhhhhhhhhhhhh.",
    ],
};

// ---------------------------------------------------------------------------
// 2. Claude (Crab 1 路 Pure Terracotta + Sunburst Daisy) 鈥?16脳12
// ---------------------------------------------------------------------------

const BANK_CLAUDE: SpriteBank = SpriteBank {
    idle0: &[
        "................",
        "...........w....",
        "..ooooooooowyw..",
        "..ooooooooowok..",
        "..ooEooooooEoo..",
        "..ooEooooooEoo..",
        "oooooooooooooooo",
        "ssooooooooooooss",
        "..oooooooooooo..",
        "...o.o....o.o...",
        "...o.o....o.o...",
        "..hhhhhhhhhhhh..",
    ],
    idle1: &[
        "................",
        "................",
        "...........w....",
        "..ooooooooowyw..",
        "..ooEoooooowok..",
        "..ooEooooooEoo..",
        "oooooooooooooooo",
        "ssooooooooooooss",
        "..oooooooooooo..",
        "...o.o....o.o...",
        "...o.o....o.o...",
        "..hhhhhhhhhhhh..",
    ],
    blink: &[
        "................",
        "...........w....",
        "..ooooooooowyw..",
        "..ooooooooowok..",
        "..oooooooooooo..",
        "..oEEooooooEEo..",
        "oooooooooooooooo",
        "ssooooooooooooss",
        "..oooooooooooo..",
        "...o.o....o.o...",
        "...o.o....o.o...",
        "..hhhhhhhhhhhh..",
    ],
    typing0: &[
        "................",
        "...........w....",
        "..ooooooooowyw..",
        "..ooooooooowok..",
        "..ooEooooooEoo..",
        "..ooEooooooEoo..",
        "ooooooooooooobbb",
        "ssooooooooooobyb",
        "..ooooooooooobbb",
        "...o.o....o.o...",
        "...s.o....o.s...",
        "..hhhhhhhhhhhh..",
    ],
    typing1: &[
        "................",
        "................",
        "...........w....",
        "..ooooooooowyw..",
        "..ooEoooooowok..",
        "..ooEooooooEobbb",
        "ooooooooooooobyb",
        "ssooooooooooobbb",
        "..oooooooooooo..",
        "...o.s....s.o...",
        "...o.o....o.o...",
        "..hhhhhhhhhhhh..",
    ],
    happy0: &[
        "oo.........w..oo",
        "oo.oooooooowywoo",
        ".o.oooooooowoko.",
        "..ooEooooooEoo..",
        "..oeoooooooooe..",
        "..oooooooooooo..",
        "..oooooooooooo..",
        "...o.o....o.o...",
        "...o.o....o.o...",
        "................",
        "................",
        "..hhhhhhhhhhhh..",
    ],
    happy1: &[
        "................",
        "...........w....",
        "..ooooooooowyw..",
        "..ooooooooowok..",
        "..ooEooooooEoo..",
        "..oeoooooooooe..",
        "oooooooooooooooo",
        "ssooooooooooooss",
        "..oooooooooooo..",
        "...o.o....o.o...",
        "...o.o....o.o...",
        ".hhhhhhhhhhhhhh.",
    ],
    pet0: &[
        "................",
        "................",
        "...........w....",
        ".oooooooooowyw..",
        ".oooooooooowok..",
        ".oeEEooooooEEeo.",
        "oooooooooooooooo",
        "ssooooooooooooss",
        "..oooooooooooo..",
        "...o.o....o.o...",
        "...o.o....o.o...",
        ".hhhhhhhhhhhhhh.",
    ],
    pet1: &[
        "................",
        "................",
        "...........w....",
        "..ooooooooowyw..",
        "..ooooooooowok..",
        "..oeEEooooEEeo..",
        "oooooooooooooooo",
        "ssooooooooooooss",
        "..oooooooooooo..",
        "...o.o....o.o...",
        "...o.o....o.o...",
        "..hhhhhhhhhhhh..",
    ],
    feed0: &[
        "................",
        "...........w....",
        "..ooooooooowyw..",
        "..ooooooooowok..",
        "..ooEooooooEoo..",
        "..oeEooooooEeo..",
        "oooooooooooooy..",
        "ssooooooooooyyy.",
        "..oooooooooooy..",
        "...o.o....o.o...",
        "...o.o....o.o...",
        "..hhhhhhhhhhhh..",
    ],
    feed1: &[
        "................",
        "................",
        "...........w....",
        "..ooooooooowyw..",
        "..ooooooooowok..",
        "..oeEEooooEEeo..",
        "oooooooooooooy..",
        "ssoooooooooooy..",
        "..oooooooooooo..",
        "...o.o....o.o...",
        "...o.o....o.o...",
        "..hhhhhhhhhhhh..",
    ],
    drag0: &[
        "................",
        "...........w....",
        "..ooooooooowyw..",
        "..ooooooooowok..",
        "..ooEooooooEoo..",
        "..ooEooooooEoo..",
        "oooooooooooooooo",
        "ssooooooooooooss",
        "..oooooooooooo..",
        "...o.o....o.o...",
        "..o...o..o...o..",
        "................",
    ],
    drag1: &[
        "................",
        "...........w....",
        "..ooooooooowyw..",
        "..ooooooooowok..",
        "..ooEooooooEoo..",
        "..ooEooooooEoo..",
        "oooooooooooooooo",
        "ssooooooooooooss",
        "..oooooooooooo..",
        "..o.o......o.o..",
        "...o.o....o.o...",
        "................",
    ],
    yawn: &[
        "................",
        "................",
        "...........w....",
        "..ooooooooowyw..",
        "..ooooooooowok..",
        "..oEEoeeooEEo...",
        "ooooooeeoooooooo",
        "ssooooooooooooss",
        "..oooooooooooo..",
        "...o.o....o.o...",
        "...o.o....o.o...",
        "..hhhhhhhhhhhh..",
    ],
    sleep0: &[
        "................",
        "................",
        "................",
        "................",
        "...........w....",
        ".oooooooooowyw..",
        ".oosssoooossok..",
        "oooooooooooooooo",
        "ssooooooooooooss",
        "..oooooooooooo..",
        "...o.o....o.o...",
        ".hhhhhhhhhhhhhh.",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        "................",
        "................",
        ".oooooooooowyw..",
        ".oosssoooossok..",
        "oooooooooooooooo",
        "ssooooooooooooss",
        "..oooooooooooo..",
        "...o.o....o.o...",
        ".hhhhhhhhhhhhhh.",
    ],
};

// ---------------------------------------------------------------------------
// 3. 澶ц偉楸?(Whale 2 路 Clean Ahoge Chubby Whale) 鈥?16脳12
// ---------------------------------------------------------------------------

const BANK_WHALE: SpriteBank = SpriteBank {
    idle0: &[
        "......bb........",
        "...bbbbbbbb.....",
        "..bbbbbbbbbl.d.d",
        ".bbbbbbbbbbbbddd",
        ".bbEbbbbbbEbb.d.",
        "dbbEbbbbbbEbbdd.",
        "dbbwwwwwwwwbbdd.",
        ".bbwwwwwwwwbbb..",
        ".bbwwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        "..hhhhhhhhhhhh..",
    ],
    idle1: &[
        "................",
        "......bb........",
        "...bbbbbbbb..d.d",
        "..bbbbbbbbbl.ddd",
        ".bbEbbbbbbEbb.d.",
        "dbbEbbbbbbEbbdd.",
        "dbbwwwwwwwwbbdd.",
        ".bbwwwwwwwwbbb..",
        ".bbwwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        "..hhhhhhhhhhhh..",
    ],
    blink: &[
        "......bb........",
        "...bbbbbbbb.....",
        "..bbbbbbbbbl.d.d",
        ".bbbbbbbbbbbbddd",
        ".bbbbbbbbbbbb.d.",
        "dbddbbbbbbddbdd.",
        "dbbwwwwwwwwbbdd.",
        ".bbwwwwwwwwbbb..",
        ".bbwwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        "..hhhhhhhhhhhh..",
    ],
    typing0: &[
        "......bb........",
        "...bbbbbbbb..d.d",
        "..bbbbbbbbbl.ddd",
        ".bbbbbbbbbbbb.d.",
        ".bbEbbbbbbEbbdd.",
        "dbbEbbbbbbEbbdd.",
        ".dbwwwwwwwwbb...",
        "dd.wwwwwwwwbbb..",
        ".bbwwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        "..hhhhhhhhhhhh..",
    ],
    typing1: &[
        "................",
        "......bb........",
        "...bbbbbbbb.....",
        "..bbbbbbbbbl.d.d",
        ".bbEbbbbbbEbbddd",
        "dbbEbbbbbbEbb.d.",
        "dbbwwwwwwwwbbdd.",
        ".bbwwwwwwwwbbb..",
        "dd.wwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        "..hhhhhhhhhhhh..",
    ],
    happy0: &[
        "...bbbbbbbb.....",
        "..bbbbbbbbbl.d.d",
        ".bbbbbbbbbbbbddd",
        ".bbEbbbbbbEbb.d.",
        "dbebbbbbbbebbdd.",
        "dbbwwwwwwwwbbdd.",
        ".bbwwwwwwwwbbb..",
        "..dssssssssd....",
        "...dddddddd.....",
        "................",
        "................",
        "..hhhhhhhhhhhh..",
    ],
    happy1: &[
        "......bb........",
        "...bbbbbbbb..d.d",
        "..bbbbbbbbbl.ddd",
        ".bbbbbbbbbbbb.d.",
        ".bbEbbbbbbEbbdd.",
        "dbebbbbbbbebbdd.",
        "dbbwwwwwwwwbbb..",
        ".bbwwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        "...dddddddd.....",
        ".hhhhhhhhhhhhhh.",
    ],
    pet0: &[
        "................",
        "......bb........",
        "...bbbbbbbb.....",
        "..bbbbbbbbbl.d.d",
        ".bbbbbbbbbbbbddd",
        "dbeddbbbbddbe.d.",
        "dbbwwwwwwwwbbdd.",
        ".bbwwwwwwwwbbb..",
        ".bbwwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        ".hhhhhhhhhhhhhh.",
    ],
    pet1: &[
        "................",
        "......bb........",
        "...bbbbbbbb..d.d",
        "..bbbbbbbbbl.ddd",
        ".bbbbbbbbbbbb.d.",
        "dbeddbbbbddbedd.",
        "dbbwwwwwwwwbbdd.",
        ".bbwwwwwwwwbbb..",
        ".bbwwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        "..hhhhhhhhhhhh..",
    ],
    feed0: &[
        "......bb........",
        "...bbbbbbbb.....",
        "..bbbbbbbbbl.d.d",
        ".bbbbbbbbbbbbddd",
        ".bbEbbbbbbEbb.d.",
        "dbebbbbbbbebbdd.",
        "dbbwwwwwwwwbyyd.",
        ".bbwwwwwwwwbyy..",
        ".bbwwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        "..hhhhhhhhhhhh..",
    ],
    feed1: &[
        "................",
        "......bb........",
        "...bbbbbbbb..d.d",
        "..bbbbbbbbbl.ddd",
        ".bbbbbbbbbbbb.d.",
        "dbeddbbbbddbedd.",
        "dbbwwwwwwwwbydd.",
        ".bbwwwwwwwwbbb..",
        ".bbwwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        "..hhhhhhhhhhhh..",
    ],
    drag0: &[
        "......bb........",
        "...bbbbbbbb.....",
        "..bbbbbbbbbl.d.d",
        ".bbbbbbbbbbbbddd",
        ".bbEbbbbbbEbb.d.",
        "dbbEbbbbbbEbbdd.",
        "dbbwwwwwwwwbbdd.",
        ".bbwwwwwwwwbbb..",
        ".bbwwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        "................",
    ],
    drag1: &[
        "......bb........",
        "...bbbbbbbb..d.d",
        "..bbbbbbbbbl.ddd",
        ".bbbbbbbbbbbb.d.",
        ".bbEbbbbbbEbbdd.",
        "dbbEbbbbbbEbbdd.",
        "dbbwwwwwwwwbbb..",
        ".bbwwwwwwwwbb...",
        ".bbwwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        "................",
    ],
    yawn: &[
        "................",
        "......bb........",
        "...bbbbbbbb.....",
        "..bbbbbbbbbl.d.d",
        ".bbbbbbbbbbbbddd",
        "dbddbeebbbddb.d.",
        "dbbwwweewwwbbdd.",
        ".bbwwwwwwwwbbb..",
        ".bbwwwwwwwwbb...",
        "..dssssssssd....",
        "...dddddddd.....",
        "..hhhhhhhhhhhh..",
    ],
    sleep0: &[
        "................",
        "................",
        "................",
        "................",
        "...bbbbbbbb.....",
        "..bbbbbbbbbl....",
        ".bddbbbbbbddb.d.",
        ".bbwwwwwwwwbbddd",
        "dbbwwwwwwwwbb.d.",
        ".bdssssssssdb...",
        "..dddddddddd....",
        ".hhhhhhhhhhhhhh.",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        "................",
        "................",
        "..bbbbbbbbbl....",
        ".bddbbbbbbddb.d.",
        ".bbwwwwwwwwbbddd",
        "dbbwwwwwwwwbb.d.",
        ".bdssssssssdb...",
        "..dddddddddd....",
        ".hhhhhhhhhhhhhh.",
    ],
};

// ---------------------------------------------------------------------------
// 4. GPT (GPT 2 路 Spread-Wing Frost-White Dragon) 鈥?16脳12
// ---------------------------------------------------------------------------

const BANK_GPT: SpriteBank = SpriteBank {
    idle0: &[
        ".ds....w.....sd.",
        "..sd........ds..",
        "..slllllllllls..",
        "dd.llwwwwwwll.dd",
        "dswlvwwwwwwvlwsd",
        "d.slvwwwwwwvls.d",
        "...llwwwwwwll.ds",
        "..sllwwwwwwllsd.",
        "..sllwwwwwwlls..",
        "...ssllllllss...",
        "...dd......dd...",
        "..hhhhhhhhhhhh..",
    ],
    idle1: &[
        "................",
        ".ds....w.....sd.",
        "..sd........ds..",
        "..slllllllllls..",
        "ddslvwwwwwwvlsdd",
        "d.slvwwwwwwvls.d",
        "...llwwwwwwllsd.",
        "..sllwwwwwwlls..",
        "..sllwwwwwwlls..",
        "...ssllllllss...",
        "...dd......dd...",
        "..hhhhhhhhhhhh..",
    ],
    blink: &[
        ".ds....w.....sd.",
        "..sd........ds..",
        "..slllllllllls..",
        "dd.llwwwwwwll.dd",
        "dswlwwwwwwwwlwsd",
        "d.slddwwwwddls.d",
        "...llwwwwwwll.ds",
        "..sllwwwwwwllsd.",
        "..sllwwwwwwlls..",
        "...ssllllllss...",
        "...dd......dd...",
        "..hhhhhhhhhhhh..",
    ],
    typing0: &[
        ".ds....w.....sd.",
        "..sd........ds..",
        "dd.slllllllllsdd",
        "dswllwwwwwwllwsd",
        "..slvwwwwwwvls..",
        "..slvwwwwwwvls..",
        "..sllwwwwwwllsd.",
        "..sllwwwwwwlls..",
        "...dd.llll.dd...",
        "....dd....dd....",
        "................",
        "..hhhhhhhhhhhh..",
    ],
    typing1: &[
        "................",
        ".ds....w.....sd.",
        "..sd........ds..",
        "..slllllllllls..",
        "ddslvwwwwwwvlsdd",
        "d.slvwwwwwwvls.d",
        "..sllwwwwwwll.ds",
        "..sllwwwwwwllsd.",
        "...ssllllllss...",
        "..dd........dd..",
        "................",
        "..hhhhhhhhhhhh..",
    ],
    happy0: &[
        ".ds..........sd.",
        "ddsd........dsdd",
        "dswslllllllllswd",
        "..slvwwwwwwvls..",
        "..slpwwwwwwpls..",
        "..sllwwwwwwllsd.",
        "...ssllllllss...",
        "...dd......dd...",
        "................",
        "................",
        "................",
        "..hhhhhhhhhhhh..",
    ],
    happy1: &[
        ".ds....w.....sd.",
        "..sd........ds..",
        "..slllllllllls..",
        "dd.llwwwwwwll.dd",
        "dswlvwwwwwwvlwsd",
        "d.slpwwwwwwpls.d",
        "..sllwwwwwwllsd.",
        "...dd......dd...",
        "...dd......dd...",
        "................",
        "................",
        ".hhhhhhhhhhhhhh.",
    ],
    pet0: &[
        "................",
        ".ds....w.....sd.",
        "..sd........ds..",
        ".ssllllllllllss.",
        "ds.lpddwwddplsd.",
        "d..llwwwwwwll.d.",
        "..sllwwwwwwllsd.",
        "..sllwwwwwwlls..",
        "...ssllllllss...",
        "...dd......dd...",
        "................",
        ".hhhhhhhhhhhhhh.",
    ],
    pet1: &[
        "................",
        ".ds....w.....sd.",
        "..sd........ds..",
        "..slllllllllls..",
        "ds.lpddwwddplsd.",
        "d..llwwwwwwll.d.",
        "..sllwwwwwwll.ds",
        "..sllwwwwwwllsd.",
        "...ssllllllss...",
        "...dd......dd...",
        "................",
        "..hhhhhhhhhhhh..",
    ],
    feed0: &[
        ".ds....w.....sd.",
        "..sd........ds..",
        "..slllllllllls..",
        "dd.llwwwwwwll.dd",
        "dswlvwwwwwwvlwsd",
        "d.slpwwwwwwpls.d",
        "...llwwwwwwlyy.s",
        "..sllwwwwwwlyysd",
        "..sllwwwwwwlls..",
        "...ssllllllss...",
        "...dd......dd...",
        "..hhhhhhhhhhhh..",
    ],
    feed1: &[
        "................",
        ".ds....w.....sd.",
        "..sd........ds..",
        "..slllllllllls..",
        "ddslpddwwddplsdd",
        "d.sllwwwwwwlls.d",
        "...llwwwwwwlysd.",
        "..sllwwwwwwlls..",
        "..sllwwwwwwlls..",
        "...ssllllllss...",
        "...dd......dd...",
        "..hhhhhhhhhhhh..",
    ],
    drag0: &[
        ".ds....w.....sd.",
        "..sd........ds..",
        "dd.slllllllllsdd",
        "dswllwwwwwwllwsd",
        "d.slvwwwwwwvls.d",
        "..slvwwwwwwvls..",
        "...llwwwwwwll.ds",
        "..sllwwwwwwllsd.",
        "...ssllllllss...",
        "...dd......dd...",
        "...dd......dd...",
        "................",
    ],
    drag1: &[
        ".ds....w.....sd.",
        "..sd........ds..",
        "..slllllllllls..",
        "dd.llwwwwwwll.dd",
        "dswlvwwwwwwvlwsd",
        "d.slvwwwwwwvls.d",
        "...llwwwwwwllsd.",
        "..sllwwwwwwlls..",
        "...ssllllllss...",
        "..dd........dd..",
        "..dd........dd..",
        "................",
    ],
    yawn: &[
        "................",
        ".ds....w.....sd.",
        "..sd........ds..",
        "..slllllllllls..",
        "dd.lddppppddll.d",
        "d..llwppppwll..d",
        "..sllwwwwwwllsd.",
        "..sllwwwwwwlls..",
        "...ssllllllss...",
        "...dd......dd...",
        "................",
        "..hhhhhhhhhhhh..",
    ],
    sleep0: &[
        "................",
        "................",
        "................",
        ".ds..........sd.",
        "..sd........ds..",
        ".ssllllllllllss.",
        "ds.lddwwwwddlsd.",
        "d..llwwwwwwll.d.",
        "..sllwwwwwwllsd.",
        "...ssllllllss...",
        "..dddd....dddd..",
        ".hhhhhhhhhhhhhh.",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        "................",
        ".ds..........sd.",
        ".dsdlllllllldsd.",
        "ds.lddwwwwddlsd.",
        "d..llwwwwwwll.d.",
        "..sllwwwwwwllsd.",
        "...ssllllllss...",
        "..dddd....dddd..",
        ".hhhhhhhhhhhhhh.",
    ],
};

// ---------------------------------------------------------------------------
// Style 2: Chibi (16脳16 Square Big-Head + 3脳3 9-Pixel Body + 2px Hands/Feet)
// ---------------------------------------------------------------------------

const CHIBI_GEMINI: SpriteBank = SpriteBank {
    idle0: &[
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaawad..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafLfffRfabb..",
        ".bbcfLfffRfcbb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..cc..nnn..cc...",
        "..c..fnvnf..ca..",
        "......www...abc.",
        "......v.v....c..",
        "................",
        "....hhhhhhh.....",
    ],
    idle1: &[
        "................",
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafLfffRfabb..",
        ".bbcfLfffRfcbb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..cc..nnn..cc.a.",
        "..c..fnvnf..cab.",
        "......www....c..",
        "......v.v.......",
        "................",
        "....hhhhhhh.....",
    ],
    blink: &[
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaawad..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafffffffabb..",
        ".bbcfdfffdfcbb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..cc..nnn..cc...",
        "..c..fnvnf..ca..",
        "......www...abc.",
        "......v.v....c..",
        "................",
        "....hhhhhhh.....",
    ],
    typing0: &[
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaawad..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafLfffRfabb..",
        ".bbcfLfffRfcbb..",
        ".bccfefffefccy..",
        ".bcccfffffccy...",
        "..cc..nnn..y....",
        "..c...nvnf..ca..",
        "......www...abc.",
        "......v.v....c..",
        "................",
        "....hhhhhhh.....",
    ],
    typing1: &[
        "................",
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafLfffRfabb..",
        ".bbcfLfffRfcby..",
        ".bccfefffefcy...",
        ".bcccfffffcy....",
        "..cc..nnnf..ca..",
        "..c..fnvn...cab.",
        "......www....c..",
        "......v.v.......",
        "................",
        "....hhhhhhh.....",
    ],
    happy0: &[
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaawad..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafLfffRfabb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..cf..nnn..fc...",
        "..c...nvn...ca..",
        "......www...abc.",
        "......v.v....c..",
        "................",
        "................",
        "................",
        "....hhhhhhh.....",
    ],
    happy1: &[
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaawad..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafLfffRfabb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..cc..nnn..cc...",
        "..c..fnvnf..ca..",
        "......www...abc.",
        "......v.v....c..",
        "......v.v.......",
        "................",
        "...hhhhhhhhh....",
    ],
    pet0: &[
        "................",
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafffffffabb..",
        ".bbcedfffdecbb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..cc..nnn..cc...",
        "..c..fnvnf..ca..",
        "......www...abc.",
        "......v.v....c..",
        "................",
        "...hhhhhhhhh....",
    ],
    pet1: &[
        "................",
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafffffffabb..",
        ".bbcedfffdecbb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..cc..nnn..cc.a.",
        "..c..fnvnf..cab.",
        "......www....c..",
        "......v.v.......",
        "................",
        "....hhhhhhh.....",
    ],
    feed0: &[
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaawad..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafLfffRfabb..",
        ".bbcfLfffRfcbb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..cc..nnn.yyc...",
        "..c..fnvnfyyca..",
        "......www...abc.",
        "......v.v....c..",
        "................",
        "....hhhhhhh.....",
    ],
    feed1: &[
        "................",
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafffffffabb..",
        ".bbcedfffdecbb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..cc..nnn.ycc...",
        "..c..fnvnf..ca..",
        "......www...abc.",
        "......v.v....c..",
        "................",
        "....hhhhhhh.....",
    ],
    drag0: &[
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaawad..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafLfffRfabb..",
        ".bbcfLfffRfcbb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..cf..nnn..fc...",
        "..c...nvn...ca..",
        "......www...abc.",
        ".....v...v...c..",
        "................",
        "................",
    ],
    drag1: &[
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaawad..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafLfffRfabb..",
        ".bbcfLfffRfcbb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..cc..nnn..cc...",
        "..c..fnvnf..cab.",
        "......www....c..",
        "......v.v.......",
        "................",
        "................",
    ],
    yawn: &[
        "................",
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaaswd..",
        ".bbaafffffawbb..",
        ".bbafffffffabb..",
        ".bbcfdfffdfcbb..",
        ".bccffeefeffcb..",
        ".bcccfffffcccb..",
        "..cc..nnn..cc...",
        "..c..fnvnf..ca..",
        "......www...abc.",
        "......v.v....c..",
        "................",
        "....hhhhhhh.....",
    ],
    sleep0: &[
        "................",
        "................",
        "................",
        ".......a........",
        "..da.......ad...",
        ".daea.aaa.aead..",
        ".daaaaaaaaaswd..",
        ".bbafffffffabb..",
        ".bbcfdfffdfcbb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..c..fnvnf..ca..",
        "...aa.www.aabc..",
        "....abcccbacc...",
        ".....ccccc......",
        "...hhhhhhhhh....",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        "................",
        ".......a........",
        ".ddaea.a.aeadd..",
        ".daaaaaaaaaswd..",
        ".bbafffffffabb..",
        ".bbcfdfffdfcbb..",
        ".bccfefffefccb..",
        ".bcccfffffcccb..",
        "..c..fnvnf..ca..",
        "...aa.www.aabc..",
        "....abcccbacc...",
        ".....ccccc......",
        "...hhhhhhhhh....",
    ],
};

const CHIBI_CLAUDE: SpriteBank = SpriteBank {
    idle0: &[
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooooooooowsk..",
        ".ooofffffffooo..",
        ".oofAfffffAfoo..",
        ".oofAfffffAfoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".ss...kkk...ss..",
        ".s...fowof...s..",
        "......www.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    idle1: &[
        "................",
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooffffffowsk..",
        ".oofAfffffAfoo..",
        ".oofAfffffAfoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".ss...kkk...ss..",
        ".s...fowof...s..",
        "......www.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    blink: &[
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooooooooowsk..",
        ".ooofffffffooo..",
        ".oofffffffffoo..",
        ".oofsfffffsfoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".ss...kkk...ss..",
        ".s...fowof...s..",
        "......www.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    typing0: &[
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooooooooowsk..",
        ".ooofffffffooo..",
        ".oofAfffffAfoo..",
        ".oofAfffffAfoo..",
        ".oofefffffefoo..",
        ".sooofffffobbb..",
        ".ss...kkk..byb..",
        ".s...fowof.bbb..",
        "......www.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    typing1: &[
        "................",
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooffffffowsk..",
        ".oofAfffffAfoo..",
        ".oofAfffffAfoo..",
        ".oofefffffebbb..",
        ".sooofffffobyb..",
        ".ss...kkk..bbb..",
        ".s...fowof...s..",
        "......www.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    happy0: &[
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooooooooowsk..",
        ".ooofffffffooo..",
        ".oofAfffffAfoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".sf...kkk...fs..",
        ".s....owo....s..",
        "......www.......",
        "......k.k.......",
        "................",
        "................",
        "................",
        "....hhhhhhh.....",
    ],
    happy1: &[
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooooooooowsk..",
        ".ooofffffffooo..",
        ".oofAfffffAfoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".ss...kkk...ss..",
        ".s...fowof...s..",
        "......www.......",
        "......k.k.......",
        "......k.k.......",
        "................",
        "...hhhhhhhhh....",
    ],
    pet0: &[
        "................",
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooffffffowsk..",
        ".oofffffffffoo..",
        ".ooesfffffseoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".ss...kkk...ss..",
        ".s...fowof...s..",
        "......www.......",
        "......k.k.......",
        "................",
        "...hhhhhhhhh....",
    ],
    pet1: &[
        "................",
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooffffffowsk..",
        ".oofffffffffoo..",
        ".ooesfffffseoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".ss...kkk...ss..",
        ".s...fowof...s..",
        "......www.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    feed0: &[
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooooooooowsk..",
        ".ooofffffffooo..",
        ".oofAfffffAfoo..",
        ".oofAfffffAfoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".ss...kkk.yyss..",
        ".s...fowofyy.s..",
        "......www.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    feed1: &[
        "................",
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooffffffowsk..",
        ".oofffffffffoo..",
        ".ooesfffffseoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".ss...kkk.y.ss..",
        ".s...fowof...s..",
        "......www.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    drag0: &[
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooooooooowsk..",
        ".ooofffffffooo..",
        ".oofAfffffAfoo..",
        ".oofAfffffAfoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".sf...kkk...fs..",
        ".s....owo....s..",
        "......www.......",
        ".....k...k......",
        "................",
        "................",
    ],
    drag1: &[
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooooooooowsk..",
        ".ooofffffffooo..",
        ".oofAfffffAfoo..",
        ".oofAfffffAfoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".ss...kkk...ss..",
        ".s...fowof...s..",
        "......www.......",
        "......k.k.......",
        "................",
        "................",
    ],
    yawn: &[
        "................",
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooffffffowsk..",
        ".oofffffffffoo..",
        ".oofsfffffsfoo..",
        ".ooffeefeefooo..",
        ".sooofffffooss..",
        ".ss...kkk...ss..",
        ".s...fowof...s..",
        "......www.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    sleep0: &[
        "................",
        "................",
        "................",
        "..ooooooooooo...",
        ".oolllllloowoo..",
        ".olooooooowywk..",
        ".oooffffffowsk..",
        ".oofffffffffoo..",
        ".oofsfffffsfoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".s...fowof...s..",
        "...ss.www.ss....",
        "....sssssss.....",
        "................",
        "...hhhhhhhhh....",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        "................",
        "..ooooooooooo...",
        "oollllllloowyk..",
        ".oooffffffowsk..",
        ".oofffffffffoo..",
        ".oofsfffffsfoo..",
        ".oofefffffefoo..",
        ".sooofffffooss..",
        ".s...fowof...s..",
        "...ss.www.ss....",
        "....sssssss.....",
        "................",
        "...hhhhhhhhh....",
    ],
};

const CHIBI_WHALE: SpriteBank = SpriteBank {
    idle0: &[
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        ".dbbbbbbbbbbbd..",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfifffffifbb..",
        ".bbfifffffifbb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..d...ddd...d.d.",
        "..d..fdwdf..ddd.",
        "......www..dsd..",
        "......d.d..dd...",
        "................",
        "....hhhhhhh.....",
    ],
    idle1: &[
        "................",
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfifffffifbb..",
        ".bbfifffffifbb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..d...ddd....d.d",
        "..d..fdwdf...ddd",
        "......www..dsdd.",
        "......d.d..dd...",
        "................",
        "....hhhhhhh.....",
    ],
    blink: &[
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        ".dbbbbbbbbbbbd..",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfffffffffbb..",
        ".bbfdfffffdfbb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..d...ddd...d.d.",
        "..d..fdwdf..ddd.",
        "......www..dsd..",
        "......d.d..dd...",
        "................",
        "....hhhhhhh.....",
    ],
    typing0: &[
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        ".dbbbbbbbbbbbd..",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfifffffifbb..",
        ".bbfifffffifbb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..df..ddd..fd.d.",
        "..d...dwd...ddd.",
        "......www..dsd..",
        "......d.d..dd...",
        "................",
        "....hhhhhhh.....",
    ],
    typing1: &[
        "................",
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfifffffifbb..",
        ".bbfifffffifbb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..d...ddd....d.d",
        "..d..fdwdf...ddd",
        "......www..dsdd.",
        "......d.d..dd...",
        "................",
        "....hhhhhhh.....",
    ],
    happy0: &[
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        ".dbbbbbbbbbbbd..",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfifffffifbb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..df..ddd..fd.d.",
        "..d...dwd...ddd.",
        "......www..dsd..",
        "......d.d..dd...",
        "................",
        "................",
        "................",
        "....hhhhhhh.....",
    ],
    happy1: &[
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        ".dbbbbbbbbbbbd..",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfifffffifbb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..d...ddd...d.d.",
        "..d..fdwdf..ddd.",
        "......www..dsd..",
        "......d.d..dd...",
        "......d.d.......",
        "................",
        "...hhhhhhhhh....",
    ],
    pet0: &[
        "................",
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfffffffffbb..",
        ".bbedfffffdebb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..d...ddd...d.d.",
        "..d..fdwdf..ddd.",
        "......www..dsd..",
        "......d.d..dd...",
        "................",
        "...hhhhhhhhh....",
    ],
    pet1: &[
        "................",
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfffffffffbb..",
        ".bbedfffffdebb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..d...ddd....d.d",
        "..d..fdwdf...ddd",
        "......www..dsdd.",
        "......d.d..dd...",
        "................",
        "....hhhhhhh.....",
    ],
    feed0: &[
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        ".dbbbbbbbbbbbd..",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfifffffifbb..",
        ".bbfifffffifbb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..d...ddd.yyd.d.",
        "..d..fdwdfyyddd.",
        "......www..dsd..",
        "......d.d..dd...",
        "................",
        "....hhhhhhh.....",
    ],
    feed1: &[
        "................",
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfffffffffbb..",
        ".bbedfffffdebb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..d...ddd.y.d.d.",
        "..d..fdwdf..ddd.",
        "......www..dsd..",
        "......d.d..dd...",
        "................",
        "....hhhhhhh.....",
    ],
    drag0: &[
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        ".dbbbbbbbbbbbd..",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfifffffifbb..",
        ".bbfifffffifbb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..df..ddd..fd.d.",
        "..d...dwd...ddd.",
        "......www..dsd..",
        ".....d...d.dd...",
        "................",
        "................",
    ],
    drag1: &[
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        ".dbbbbbbbbbbbd..",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfifffffifbb..",
        ".bbfifffffifbb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..d...ddd....d.d",
        "..d..fdwdf...ddd",
        "......www..dsdd.",
        "......d.d..dd...",
        "................",
        "................",
    ],
    yawn: &[
        "................",
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        "dwbbbbbbbbbbbwd.",
        ".bbbfffffffbbb..",
        ".bbfffffffffbb..",
        ".bbfdfffffdfbb..",
        ".lbfeefffeefbl..",
        ".llbbfffffbbll..",
        "..d...ddd...d.d.",
        "..d..fdwdf..ddd.",
        "......www..dsd..",
        "......d.d..dd...",
        "................",
        "....hhhhhhh.....",
    ],
    sleep0: &[
        "................",
        "................",
        "................",
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        "dwbbfffffffbbwd.",
        ".bbfffffffffbb..",
        ".bbfdfffffdfbb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..d..fdwdf..ddd.",
        "...dd.www.dsdd..",
        "....ddddddd.....",
        "................",
        "...hhhhhhhhh....",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        "................",
        ".......b........",
        "...wwwwwwwww....",
        "..bbbbbbbbbbl...",
        "dwbbfffffffbbwd.",
        ".bbfdfffffdfbb..",
        ".lbfefffffefbl..",
        ".llbbfffffbbll..",
        "..d..fdwdf..ddd.",
        "...dd.www.dsdd..",
        "....ddddddd.....",
        "................",
        "...hhhhhhhhh....",
    ],
};

const CHIBI_GPT: SpriteBank = SpriteBank {
    idle0: &[
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".llwwwwwwwwwll..",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfvfffffvfll..",
        ".llfvfffffvfll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d.s...sss...s.d.",
        ".....fwlwf...sl.",
        "......www..slsd.",
        "......s.s...sd..",
        "................",
        "....hhhhhhh.....",
    ],
    idle1: &[
        "................",
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfvfffffvfll..",
        ".llfvfffffvfll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d.s...sss...s.d.",
        ".....fwlwf..sld.",
        "......www..sls..",
        "......s.s...s...",
        "................",
        "....hhhhhhh.....",
    ],
    blink: &[
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".llwwwwwwwwwll..",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfffffffffll..",
        ".llfdfffffdfll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d.s...sss...s.d.",
        ".....fwlwf...sl.",
        "......www..slsd.",
        "......s.s...sd..",
        "................",
        "....hhhhhhh.....",
    ],
    typing0: &[
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".llwwwwwwwwwll..",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfvfffffvfll..",
        ".llfvfffffvfll..",
        "ds.fpfffffpf.sd.",
        "d.llfffffffll.d.",
        "...f..sss..f.sl.",
        "......wlw..slsd.",
        "......www...sd..",
        "......s.s.......",
        "................",
        "....hhhhhhh.....",
    ],
    typing1: &[
        "................",
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfvfffffvfll..",
        ".llfvfffffvfll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d.s...sss...s.d.",
        ".....fwlwf..sld.",
        "......www..sls..",
        "......s.s...s...",
        "................",
        "....hhhhhhh.....",
    ],
    happy0: &[
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".llwwwwwwwwwll..",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfvfffffvfll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d..f..sss..f..d.",
        "......wlw...sl..",
        "......www..slsd.",
        "......s.s...sd..",
        "................",
        "................",
        "................",
        "....hhhhhhh.....",
    ],
    happy1: &[
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".llwwwwwwwwwll..",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfvfffffvfll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d.s...sss...s.d.",
        ".....fwlwf...sl.",
        "......www..slsd.",
        "......s.s...sd..",
        "......s.s.......",
        "................",
        "...hhhhhhhhh....",
    ],
    pet0: &[
        "................",
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfffffffffll..",
        ".llpdfffffdpll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d.s...sss...s.d.",
        ".....fwlwf...sl.",
        "......www..slsd.",
        "......s.s...sd..",
        "................",
        "...hhhhhhhhh....",
    ],
    pet1: &[
        "................",
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfffffffffll..",
        ".llpdfffffdpll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d.s...sss...s.d.",
        ".....fwlwf..sld.",
        "......www..sls..",
        "......s.s...s...",
        "................",
        "....hhhhhhh.....",
    ],
    feed0: &[
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".llwwwwwwwwwll..",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfvfffffvfll..",
        ".llfvfffffvfll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d.s...sss.yys.d.",
        ".....fwlwfyy.sl.",
        "......www..slsd.",
        "......s.s...sd..",
        "................",
        "....hhhhhhh.....",
    ],
    feed1: &[
        "................",
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfffffffffll..",
        ".llpdfffffdpll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d.s...sss.y.s.d.",
        ".....fwlwf...sl.",
        "......www..slsd.",
        "......s.s...sd..",
        "................",
        "....hhhhhhh.....",
    ],
    drag0: &[
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".llwwwwwwwwwll..",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfvfffffvfll..",
        ".llfvfffffvfll..",
        "ds.fpfffffpf.sd.",
        "d.llfffffffll.d.",
        "...f..sss..f.sl.",
        "......wlw..slsd.",
        "......www...sd..",
        ".....s...s......",
        "................",
        "................",
    ],
    drag1: &[
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".llwwwwwwwwwll..",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfvfffffvfll..",
        ".llfvfffffvfll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d.s...sss...s.d.",
        ".....fwlwf..sld.",
        "......www..sls..",
        "......s.s...s...",
        "................",
        "................",
    ],
    yawn: &[
        "................",
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".lwwwwwwwwwwwl..",
        ".llwfffffffwll..",
        ".llfffffffffll..",
        ".llfdfffffdfll..",
        ".slffppffppfls..",
        "dsllfffffffllsd.",
        "d.s...sss...s.d.",
        ".....fwlwf...sl.",
        "......www..slsd.",
        "......s.s...sd..",
        "................",
        "....hhhhhhh.....",
    ],
    sleep0: &[
        "................",
        "................",
        "................",
        "..d.........d...",
        ".ds...www...sd..",
        "..slwwwwwwwls...",
        ".llwfffffffwll..",
        ".llfffffffffll..",
        ".llfdfffffdfll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d....fwlwf....d.",
        "...ss.www.slsd..",
        "....sssssss.....",
        "................",
        "...hhhhhhhhh....",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        "................",
        "..d.........d...",
        ".dswwwwwwwwwsd..",
        ".llwfffffffwll..",
        ".llfffffffffll..",
        ".llfdfffffdfll..",
        ".slfpfffffpfls..",
        "dsllfffffffllsd.",
        "d....fwlwf....d.",
        "...ss.www.slsd..",
        "....sssssss.....",
        "................",
        "...hhhhhhhhh....",
    ],
};

// ---------------------------------------------------------------------------
// 5. Roxy Migurdia (娲涚惇甯? 鈥?16脳12 Mascot & 16脳16 Chibi
// ---------------------------------------------------------------------------

const BANK_ROXY: SpriteBank = SpriteBank {
    idle0: &[
        ".......kkk......",
        ".....kkggkk.....",
        "....kmmmmmmk....",
        ".kkkkkkkkkkkkkk.",
        "...bbbbbbbbbb...",
        "..bbfEffffEfbb..",
        "..dbffffffffbd..",
        "..bcccmwwmcccb..",
        "..dbccwggwccbd..",
        "..d.ckkkkkkc.d..",
        ".....ww..ww.....",
        "..hhhhhhhhhhhh..",
    ],
    idle1: &[
        "................",
        ".......kkk......",
        ".....kkggkk.....",
        "....kmmmmmmk....",
        ".kkkkkkkkkkkkkk.",
        "...bbbbbbbbbb...",
        "..bbfEffffEfbb..",
        "..dbffffffffbd..",
        "..bcccmwwmcccb..",
        "..dbccwggwccbd..",
        ".....ww..ww.....",
        "..hhhhhhhhhhhh..",
    ],
    blink: &[
        ".......kkk......",
        ".....kkggkk.....",
        "....kmmmmmmk....",
        ".kkkkkkkkkkkkkk.",
        "...bbbbbbbbbb...",
        "..bbfdffffdfbb..",
        "..dbffffffffbd..",
        "..bcccmwwmcccb..",
        "..dbccwggwccbd..",
        "..d.ckkkkkkc.d..",
        ".....ww..ww.....",
        "..hhhhhhhhhhhh..",
    ],
    typing0: &[
        ".......kkk....s.",
        ".....kkggkk..sms",
        "....kmmmmmmk..m.",
        ".kkkkkkkkkkkkkm.",
        "...bbbbbbbbbb.m.",
        "..bbfEffffEfbbm.",
        "..dbffffffffbfm.",
        "..bcccmwwmcccbm.",
        "..dbccwggwccbdm.",
        "..d.ckkkkkkc..m.",
        ".....ww..ww.....",
        "..hhhhhhhhhhhh..",
    ],
    typing1: &[
        "................",
        ".......kkk....s.",
        ".....kkggkk..sms",
        "....kmmmmmmk..m.",
        ".kkkkkkkkkkkkkm.",
        "...bbbbbbbbbb.m.",
        "..bbfEffffEfbbm.",
        "..dbffffffffbfm.",
        "..bcccmwwmcccbm.",
        "..dbccwggwccbdm.",
        ".....ww..ww.....",
        "..hhhhhhhhhhhh..",
    ],
    happy0: &[
        ".....kkggkk...s.",
        "....kmmmmmmk.sms",
        ".kkkkkkkkkkkkkm.",
        "...bbbbbbbbbb.m.",
        "..bbfEffffEfbbm.",
        "..dbfeffffefbfm.",
        "..bcccmwwmcccbm.",
        "..dbccwggwccbdm.",
        "..d.ckkkkkkc..m.",
        ".....ww..ww.....",
        "................",
        "..hhhhhhhhhhhh..",
    ],
    happy1: &[
        ".......kkk......",
        ".....kkggkk...s.",
        "....kmmmmmmk.sms",
        ".kkkkkkkkkkkkkm.",
        "...bbbbbbbbbb.m.",
        "..bbfEffffEfbbm.",
        "..dbfeffffefbfm.",
        "..bcccmwwmcccbm.",
        "..dbccwggwccbdm.",
        ".....ww..ww.....",
        ".....ww..ww.....",
        ".hhhhhhhhhhhhhh.",
    ],
    pet0: &[
        "................",
        ".......kkk......",
        ".....kkggkk.....",
        "....kmmmmmmk....",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfeffffefbb..",
        "..dbfdffffdfbd..",
        "..bcccmwwmcccb..",
        "..dbccwggwccbd..",
        ".....ww..ww.....",
        "..hhhhhhhhhhhh..",
    ],
    pet1: &[
        "................",
        ".......kkk......",
        ".....kkggkk.....",
        "....kmmmmmmk....",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfeffffefbb..",
        "..dbfdffffdfbd..",
        "..bcccmwwmcccb..",
        "..dbccwggwccbd..",
        "....ww....ww....",
        "..hhhhhhhhhhhh..",
    ],
    feed0: &[
        ".......kkk......",
        ".....kkggkk.....",
        "....kmmmmmmk....",
        ".kkkkkkkkkkkkkk.",
        "...bbbbbbbbbb...",
        "..bbfEffffEfbb..",
        "..dbfffeefffbd..",
        "..bcccmwwmcfyb..",
        "..dbccwggwcbyd..",
        "..d.ckkkkkkc.d..",
        ".....ww..ww.....",
        "..hhhhhhhhhhhh..",
    ],
    feed1: &[
        "................",
        ".......kkk......",
        ".....kkggkk.....",
        "....kmmmmmmk....",
        ".kkkkkkkkkkkkkk.",
        "...bbbbbbbbbb...",
        "..bbfEffffEfbb..",
        "..dbfeffffefbd..",
        "..bcccmwwmcfyb..",
        "..dbccwggwccbd..",
        ".....ww..ww.....",
        "..hhhhhhhhhhhh..",
    ],
    drag0: &[
        ".......kkk......",
        ".....kkggkk.....",
        "....kmmmmmmk....",
        ".kkkkkkkkkkkkkk.",
        "...bbbbbbbbbb...",
        "..bbfEffffEfbb..",
        "..dbffffffffbd..",
        ".fbcccmwwmccbf..",
        "..dbccwggwccbd..",
        "..d.ckkkkkkc.d..",
        "....ww....ww....",
        "................",
    ],
    drag1: &[
        ".......kkk......",
        ".....kkggkk.....",
        "....kmmmmmmk....",
        ".kkkkkkkkkkkkkk.",
        "...bbbbbbbbbb...",
        "..bbfEffffEfbb..",
        "..dbffffffffbd..",
        "..bcccmwwmcccb..",
        ".fdbccwggwccbdf.",
        "..d.ckkkkkkc.d..",
        "......ww.ww.....",
        "................",
    ],
    yawn: &[
        ".......kkk......",
        ".....kkggkk.....",
        "....kmmmmmmk....",
        ".kkkkkkkkkkkkkk.",
        "...bbbbbbbbbb...",
        "..bbfdffffdfbb..",
        "..dbfffeefbfbd..",
        "..bcccmwwmcccb..",
        "..dbccwggwccbd..",
        "..d.ckkkkkkc.d..",
        ".....ww..ww.....",
        "..hhhhhhhhhhhh..",
    ],
    sleep0: &[
        "................",
        "................",
        "......kkkk......",
        "....kkggggkk....",
        "...kmmmmmmmmk...",
        ".kkkkkkkkkkkkkk.",
        "..bbffffffffbb..",
        "..dbfdffffdfbd..",
        "..dbfeffffefbd..",
        "..cccmwggwmccc..",
        "...cckkkkkkcc...",
        "..hhhhhhhhhhhh..",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        ".....kkkkkk.....",
        "...kmmmmmmmmk...",
        ".kkkkkkkkkkkkkk.",
        "..bbffffffffbb..",
        "..dbfdffffdfbd..",
        "..dbfeffffefbd..",
        "..cccmwggwmccc..",
        "...cckkkkkkcc...",
        "..hhhhhhhhhhhh..",
    ],
};

// ---------------------------------------------------------------------------
// 6. Eris (艾莉丝 · Mascot 2 dumpling calm / Mascot 1 Mad-Dog wildcat active) — 16×12
// ---------------------------------------------------------------------------

const BANK_ERIS: SpriteBank = SpriteBank {
    // Calm states: Mascot 2 (mini boxy dumpling Eris)
    idle0: &[
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rrkkkkkkkrr...",
        ".rrlllllllllrr..",
        ".drrfffffffdrd..",
        ".drfefffffefrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        "..d..fkwkf..d...",
        ".....swwws......",
        ".....k...k......",
        "...hhhhhhhhh....",
    ],
    idle1: &[
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rrkkkkkkkrr...",
        ".drrfffffffdrd..",
        ".drfefffffefrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        "..d..fkwkf..d...",
        ".....swwws......",
        ".....k...k......",
        "...hhhhhhhhh....",
    ],
    blink: &[
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rrkkkkkkkrr...",
        ".rrlllllllllrr..",
        ".drrfffffffdrd..",
        ".drfkfffffkfrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        "..d..fkwkf..d...",
        ".....swwws......",
        ".....k...k......",
        "...hhhhhhhhh....",
    ],
    // Active / excited states: transforms into Mascot 1 ("Mad Dog" crimson wildcat!)
    typing0: &[
        "......rl........",
        "..rr.kkkk.rr..d.",
        "..rllllllllr..r.",
        ".rrrrrrrrrrrrrd.",
        ".rrefwwwwferrd..",
        ".rrefwwwwferr...",
        ".rrpwwwwwwprr...",
        ".rr.wwkkww.rr...",
        "..rrwwwwwwrr....",
        "...rrrrrrrr.....",
        "...rr....rr.....",
        "..hhhhhhhhhh....",
    ],
    typing1: &[
        "................",
        "......rl........",
        "..rr.kkkk.rr....",
        "..rllllllllr..d.",
        ".rrefwwwwferr.r.",
        ".rrefwwwwferrrd.",
        ".rrpwwwwwwprrd..",
        "..rrwwkkwwrrr...",
        ".rr.wwwwww.rr...",
        "...rrrrrrrr.....",
        "...rr....rr.....",
        "..hhhhhhhhhh....",
    ],
    happy0: &[
        "..rr.kkkk.rr..d.",
        "..rllllllllr..r.",
        ".rrefwwwwferrrd.",
        ".rrpwwwwwwprrd..",
        "..rrwwkkwwrrr...",
        "..rrwwwwwwrr....",
        "...rrrrrrrr.....",
        "...rr....rr.....",
        "................",
        "................",
        "................",
        "..hhhhhhhhhh....",
    ],
    happy1: &[
        "......rl........",
        "..rr.kkkk.rr....",
        "..rllllllllr..d.",
        ".rrrrrrrrrrrr.r.",
        ".rrefwwwwferrrd.",
        ".rrpwwwwwwprrd..",
        "..rrwwkkwwrrr...",
        "..rrwwwwwwrr....",
        "...rrrrrrrr.....",
        "...rr....rr.....",
        "...rr....rr.....",
        ".hhhhhhhhhhhh...",
    ],
    pet0: &[
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rrkkkkkkkrr...",
        ".drrfffffffdrd..",
        ".drpkfffffkprd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        "..d..fkwkf..d...",
        ".....swwws......",
        ".....k...k......",
        "..hhhhhhhhhhh...",
    ],
    pet1: &[
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rrkkkkkkkrr...",
        ".drrfffffffdrd..",
        ".drpkfffffkprd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        "..d..fkwkf..d...",
        ".....swwws......",
        ".....k...k......",
        "...hhhhhhhhh....",
    ],
    feed0: &[
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rrkkkkkkkrr...",
        ".rrlllllllllrr..",
        ".drrfffffffdrd..",
        ".drfefffffefrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        "..d..fkwkfggd...",
        ".....swwwsgg....",
        ".....k...k......",
        "...hhhhhhhhh....",
    ],
    feed1: &[
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rrkkkkkkkrr...",
        ".drrfffffffdrd..",
        ".drpkfffffkprd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        "..d..fkwkfg.d...",
        ".....swwws......",
        ".....k...k......",
        "...hhhhhhhhh....",
    ],
    // Dragged / picked up: flustered Mad-Dog wildcat mode!
    drag0: &[
        "......rl........",
        "..rr.kkkk.rr..d.",
        "..rllllllllr..r.",
        ".rrrrrrrrrrrrrd.",
        ".rrefwwwwferrd..",
        ".rrefwwwwferr...",
        ".rrpwwwwwwprr...",
        ".rr.wwkkww.rr...",
        "..rrwwwwwwrr....",
        "..rr......rr....",
        "................",
        "................",
    ],
    drag1: &[
        "......rl........",
        "..rr.kkkk.rr....",
        "..rllllllllr..d.",
        ".rrrrrrrrrrrr.r.",
        ".rrefwwwwferrrd.",
        ".rrefwwwwferrd..",
        ".rrpwwwwwwprr...",
        "..rrwwkkwwrrr...",
        "..rrwwwwwwrr....",
        "...rr....rr.....",
        "................",
        "................",
    ],
    yawn: &[
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rrkkkkkkkrr...",
        ".drrfffffffdrd..",
        ".drfkfffffkfrd..",
        ".drfppfffppfrd..",
        ".ddrrfffffrrdd..",
        "..d..fkwkf..d...",
        ".....swwws......",
        ".....k...k......",
        "...hhhhhhhhh....",
    ],
    sleep0: &[
        "................",
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rrkkkkkkkrr...",
        ".drrfffffffdrd..",
        ".drfkfffffkfrd..",
        ".drfpfffffpfrd..",
        ".ddrrfkwkfrrdd..",
        "..dddsssssddd...",
        "................",
        "..hhhhhhhhhhh...",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        ".......rl.......",
        "..rrkkkkkkkrr...",
        ".drrfffffffdrd..",
        ".drfkfffffkfrd..",
        ".drfpfffffpfrd..",
        ".ddrrfkwkfrrdd..",
        "..dddsssssddd...",
        "................",
        "..hhhhhhhhhhh...",
    ],
};

// ---------------------------------------------------------------------------
// 7. Sylphy (希露菲 · Mascot 1 Mini White-Haired Elf Dumpling) — 16×12
// ---------------------------------------------------------------------------

const BANK_SYLPHY: SpriteBank = SpriteBank {
    idle0: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkf......",
        ".....blklb......",
        ".....b...b......",
        "...hhhhhhhhh....",
    ],
    idle1: &[
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkf......",
        ".....blklb......",
        ".....b...b......",
        "...hhhhhhhhh....",
    ],
    blink: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffkfffffkffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkf......",
        ".....blklb......",
        ".....b...b......",
        "...hhhhhhhhh....",
    ],
    typing0: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        "....f.kkk.f.....",
        ".....blklb......",
        ".....b...b......",
        "...hhhhhhhhh....",
    ],
    typing1: &[
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkf......",
        ".....blklb......",
        ".....b...b......",
        "...hhhhhhhhh....",
    ],
    happy0: &[
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "....f.kkk.f.....",
        ".....blklb......",
        ".....b...b......",
        "................",
        "................",
        "...hhhhhhhhh....",
    ],
    happy1: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkf......",
        ".....blklb......",
        ".....b...b......",
        "..hhhhhhhhhhh...",
    ],
    pet0: &[
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        "ffswfffffffwsff.",
        ".sfpkfffffkpss..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkf......",
        ".....blklb......",
        ".....b...b......",
        "..hhhhhhhhhhh...",
    ],
    pet1: &[
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        "ffswfffffffwsff.",
        ".sfpkfffffkpss..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkf......",
        ".....blklb......",
        ".....b...b......",
        "...hhhhhhhhh....",
    ],
    feed0: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkfgg....",
        ".....blklbgg....",
        ".....b...b......",
        "...hhhhhhhhh....",
    ],
    feed1: &[
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        "ffswfffffffwsff.",
        ".sfpkfffffkpss..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkfg.....",
        ".....blklb......",
        ".....b...b......",
        "...hhhhhhhhh....",
    ],
    drag0: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        "....f.kkk.f.....",
        ".....blklb......",
        "....b.....b.....",
        "................",
    ],
    drag1: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkf......",
        ".....blklb......",
        ".....b...b......",
        "................",
    ],
    yawn: &[
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        "ffswfffffffwsff.",
        ".sffkfffffkffs..",
        ".ssfppfffppfss..",
        "..sswfffffwss...",
        ".....fkkkf......",
        ".....blklb......",
        ".....b...b......",
        "...hhhhhhhhh....",
    ],
    sleep0: &[
        "................",
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        "ffswfffffffwsff.",
        ".sffkfffffkffs..",
        ".ssfpfffffpfss..",
        "..sswfkkkfss....",
        "...ssblklbss....",
        "................",
        "..hhhhhhhhhhh...",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        ".......wl.......",
        "..wwlllllllww...",
        "ffswfffffffwsff.",
        ".sffkfffffkffs..",
        ".ssfpfffffpfss..",
        "..sswfkkkfss....",
        "...ssblklbss....",
        "................",
        "..hhhhhhhhhhh...",
    ],
};

const CHIBI_ROXY: SpriteBank = SpriteBank {
    idle0: &[
        ".......kkk......",
        ".....kkggkkk....",
        "....kkggggkk....",
        "...kkmmmmmmkk...",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfEffffEfbb..",
        "..bbfEffffEfbb..",
        "..dbfeffffefbd..",
        "..dbbffffffbbd..",
        "..db..cmcc..bd..",
        "..d..fcwgcf..d..",
        "..b...wkkw...b..",
        "......w..w......",
        "................",
        "....hhhhhhh.....",
    ],
    idle1: &[
        "................",
        ".......kkk......",
        ".....kkggkkk....",
        "....kkggggkk....",
        "...kkmmmmmmkk...",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfEffffEfbb..",
        "..bbfEffffEfbb..",
        "..dbfeffffefbd..",
        "..dbbffffffbbd..",
        "..db..cmcc..bd..",
        "..d..fcwgcf..d..",
        "..b...w..w...b..",
        "................",
        "....hhhhhhh.....",
    ],
    blink: &[
        ".......kkk......",
        ".....kkggkkk....",
        "....kkggggkk....",
        "...kkmmmmmmkk...",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbffffffffbb..",
        "..bbfdffffdfbb..",
        "..dbfeffffefbd..",
        "..dbbffffffbbd..",
        "..db..cmcc..bd..",
        "..d..fcwgcf..d..",
        "..b...wkkw...b..",
        "......w..w......",
        "................",
        "....hhhhhhh.....",
    ],
    typing0: &[
        ".......kkk....s.",
        ".....kkggkkk.sms",
        "....kkggggkk..m.",
        "...kkmmmmmmkk.m.",
        ".kkkkkkkkkkkkkm.",
        "..bbbbbbbbbbbbm.",
        "..bbfEffffEfbbm.",
        "..bbfEffffEfbbm.",
        "..dbfeffffefbdm.",
        "..dbbffffffbbdm.",
        "..db..cmcc..bdm.",
        "..d..fcwgcf..fm.",
        "..b...wkkw....m.",
        "......w..w....m.",
        "................",
        "....hhhhhhh.....",
    ],
    typing1: &[
        "................",
        ".......kkk....s.",
        ".....kkggkkk.sms",
        "....kkggggkk..m.",
        "...kkmmmmmmkk.m.",
        ".kkkkkkkkkkkkkm.",
        "..bbbbbbbbbbbbm.",
        "..bbfEffffEfbbm.",
        "..bbfEffffEfbbm.",
        "..dbfeffffefbdm.",
        "..dbbffffffbbdm.",
        "..db..cmcc..bdm.",
        "..d..fcwgcf..fm.",
        "..b...w..w....m.",
        "................",
        "....hhhhhhh.....",
    ],
    happy0: &[
        ".....kkggkkk..s.",
        "....kkggggkk.sms",
        "...kkmmmmmmkk.m.",
        ".kkkkkkkkkkkkkm.",
        "..bbbbbbbbbbbbm.",
        "..bbfEffffEfbbm.",
        "..bbfEffffEfbbm.",
        "..dbfeffffefbdm.",
        "..dbbffffffbbdm.",
        "..db.fcmccf..fm.",
        "..d...cwgcd...m.",
        "..b...wkkw....m.",
        "......w..w......",
        "................",
        "................",
        "....hhhhhhh.....",
    ],
    happy1: &[
        ".......kkk......",
        ".....kkggkkk..s.",
        "....kkggggkk.sms",
        "...kkmmmmmmkk.m.",
        ".kkkkkkkkkkkkkm.",
        "..bbbbbbbbbbbbm.",
        "..bbfEffffEfbbm.",
        "..bbfEffffEfbbm.",
        "..dbfeffffefbdm.",
        "..dbbffffffbbdm.",
        "..db..cmcc..bdm.",
        "..d..fcwgcf..fm.",
        "..b...wkkw....m.",
        ".....w....w.....",
        "................",
        "...hhhhhhhhh....",
    ],
    pet0: &[
        "................",
        ".......kkk......",
        ".....kkggkkk....",
        "....kkggggkk....",
        "...kkmmmmmmkk...",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfdffffdfbb..",
        "..dbfeffffefbd..",
        "..dbbffffffbbd..",
        "..db..cmcc..bd..",
        "..d..fcwgcf..d..",
        "..b...wkkw...b..",
        "......w..w......",
        "................",
        "....hhhhhhh.....",
    ],
    pet1: &[
        "................",
        ".......kkk......",
        ".....kkggkkk....",
        "....kkggggkk....",
        "...kkmmmmmmkk...",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfdffffdfbb..",
        "..dbfeffffefbd..",
        "..dbbffffffbbd..",
        "..db..cmcc..bd..",
        "..d..fcwgcf..d..",
        "..b...wkkw...b..",
        ".....w....w.....",
        "................",
        "....hhhhhhh.....",
    ],
    feed0: &[
        ".......kkk......",
        ".....kkggkkk....",
        "....kkggggkk....",
        "...kkmmmmmmkk...",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfEffffEfbb..",
        "..bbfEffffEfbb..",
        "..dbfeffffefbd..",
        "..dbbffffffbbd..",
        "..db..cmcc.yyb..",
        "..d..fcwgcfyy...",
        "..b...wkkw...b..",
        "......w..w......",
        "................",
        "....hhhhhhh.....",
    ],
    feed1: &[
        "................",
        ".......kkk......",
        ".....kkggkkk....",
        "....kkggggkk....",
        "...kkmmmmmmkk...",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfEffffEfbb..",
        "..bbfEffffEfbb..",
        "..dbfeffffefbd..",
        "..dbbffffffbbd..",
        "..db..cmcc.fyb..",
        "..d..fcwgcf..d..",
        "..b...w..w...b..",
        "................",
        "....hhhhhhh.....",
    ],
    drag0: &[
        ".......kkk......",
        ".....kkggkkk....",
        "....kkggggkk....",
        "...kkmmmmmmkk...",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfEffffEfbb..",
        "..bbfEffffEfbb..",
        "..dbfeffffefbd..",
        "..dbbffffffbbd..",
        "..db.fcmccf.bd..",
        "..d...cwgcd..d..",
        "..b...wkkw...b..",
        ".....w....w.....",
        "................",
        "................",
    ],
    drag1: &[
        ".......kkk......",
        ".....kkggkkk....",
        "....kkggggkk....",
        "...kkmmmmmmkk...",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfEffffEfbb..",
        "..bbfEffffEfbb..",
        "..dbfeffffefbd..",
        "..dbbffffffbbd..",
        "..db..cmcc..bd..",
        "..d..fcwgcf..d..",
        "..b...wkkw...b..",
        "......w.w.......",
        "................",
        "................",
    ],
    yawn: &[
        ".......kkk......",
        ".....kkggkkk....",
        "....kkggggkk....",
        "...kkmmmmmmkk...",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfdffffdfbb..",
        "..dbfffeefbfbd..",
        "..dbfeffffefbd..",
        "..dbbffffffbbd..",
        "..db..cmcc..bd..",
        "..d..fcwgcf..d..",
        "..b...wkkw...b..",
        "......w..w......",
        "................",
        "....hhhhhhh.....",
    ],
    sleep0: &[
        "................",
        "................",
        "................",
        "......kkkk......",
        "....kkggggkk....",
        "...kmmmmmmmmk...",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfdffffdfbb..",
        "..dbfeffffefbd..",
        "..dbbffffffbbd..",
        "..d..fcmccf..d..",
        "...cc.wggw.cc...",
        "....cckkkkcc....",
        ".....cccccc.....",
        "...hhhhhhhhh....",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        "................",
        ".....kkkkkk.....",
        "...kmmmmmmmmk...",
        ".kkkkkkkkkkkkkk.",
        "..bbbbbbbbbbbb..",
        "..bbfdffffdfbb..",
        "..dbfeffffefbd..",
        "..dbbffffffbbd..",
        "..d..fcmccf..d..",
        "...cc.wggw.cc...",
        "....cckkkkcc....",
        ".....cccccc.....",
        "...hhhhhhhhh....",
    ],
};

// ---------------------------------------------------------------------------
// 6. Eris (艾莉丝 · Chibi 3 Swordswoman Outfit) — 16×16
// ---------------------------------------------------------------------------

const CHIBI_ERIS: SpriteBank = SpriteBank {
    idle0: &[
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".rrrrrrrrrrrrr..",
        ".drrfffffffdrd..",
        ".drfefffffefrd..",
        ".drfefffffefrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".dd...kgk...dd..",
        ".d...fwwwf...d..",
        "......sks.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    idle1: &[
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".drrfffffffdrd..",
        ".drfefffffefrd..",
        ".drfefffffefrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".dd...kgk...dd..",
        ".d...fwwwf...d..",
        "......sks.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    blink: &[
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".rrrrrrrrrrrrr..",
        ".drrfffffffdrd..",
        ".drfffffffffrd..",
        ".drfkfffffkfrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".dd...kgk...dd..",
        ".d...fwwwf...d..",
        "......sks.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    typing0: &[
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".rrrrrrrrrrrrr..",
        ".drrfffffffdrd..",
        ".drfefffffefrd..",
        ".drfefffffefrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".ddf..kgk..fdd..",
        ".d....www....d..",
        "......sks.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    typing1: &[
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".drrfffffffdrd..",
        ".drfefffffefrd..",
        ".drfefffffefrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".dd...kgk...dd..",
        ".d...fwwwf...d..",
        "......sks.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    happy0: &[
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".rrrrrrrrrrrrr..",
        ".drrfffffffdrd..",
        ".drfefffffefrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".ddf..kgk..fdd..",
        ".d....www....d..",
        "......sks.......",
        "......k.k.......",
        "................",
        "................",
        "................",
        "....hhhhhhh.....",
    ],
    happy1: &[
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".rrrrrrrrrrrrr..",
        ".drrfffffffdrd..",
        ".drfefffffefrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".dd...kgk...dd..",
        ".d...fwwwf...d..",
        "......sks.......",
        "......k.k.......",
        "......k.k.......",
        "................",
        "...hhhhhhhhh....",
    ],
    pet0: &[
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".drrfffffffdrd..",
        ".drfffffffffrd..",
        ".drpkfffffkprd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".dd...kgk...dd..",
        ".d...fwwwf...d..",
        "......sks.......",
        "......k.k.......",
        "................",
        "...hhhhhhhhh....",
    ],
    pet1: &[
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".drrfffffffdrd..",
        ".drfffffffffrd..",
        ".drpkfffffkprd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".dd...kgk...dd..",
        ".d...fwwwf...d..",
        "......sks.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    feed0: &[
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".rrrrrrrrrrrrr..",
        ".drrfffffffdrd..",
        ".drfefffffefrd..",
        ".drfefffffefrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".dd...kgk.ggdd..",
        ".d...fwwwfgg.d..",
        "......sks.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    feed1: &[
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".drrfffffffdrd..",
        ".drfffffffffrd..",
        ".drpkfffffkprd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".dd...kgk.g.dd..",
        ".d...fwwwf...d..",
        "......sks.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    drag0: &[
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".rrrrrrrrrrrrr..",
        ".drrfffffffdrd..",
        ".drfefffffefrd..",
        ".drfefffffefrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".ddf..kgk..fdd..",
        ".d....www....d..",
        "......sks.......",
        ".....k...k......",
        "................",
        "................",
    ],
    drag1: &[
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".rrrrrrrrrrrrr..",
        ".drrfffffffdrd..",
        ".drfefffffefrd..",
        ".drfefffffefrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".dd...kgk...dd..",
        ".d...fwwwf...d..",
        "......sks.......",
        "......k.k.......",
        "................",
        "................",
    ],
    yawn: &[
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".rrlllllllllrr..",
        ".drrfffffffdrd..",
        ".drfffffffffrd..",
        ".drfkfffffkfrd..",
        ".drfppfffppfrd..",
        ".ddrrfffffrrdd..",
        ".dd...kgk...dd..",
        ".d...fwwwf...d..",
        "......sks.......",
        "......k.k.......",
        "................",
        "....hhhhhhh.....",
    ],
    sleep0: &[
        "................",
        "................",
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".drrfffffffdrd..",
        ".drfffffffffrd..",
        ".drfkfffffkfrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".d...fwwwf...d..",
        "...dd.sks.dd....",
        "....ddddddd.....",
        "................",
        "...hhhhhhhhh....",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        "................",
        ".......rl.......",
        "...rrrrrrrrr....",
        "..rkkkkkkkkkr...",
        ".drrfffffffdrd..",
        ".drfkfffffkfrd..",
        ".drfpfffffpfrd..",
        ".ddrrfffffrrdd..",
        ".d...fwwwf...d..",
        "...dd.sks.dd....",
        "....ddddddd.....",
        "................",
        "...hhhhhhhhh....",
    ],
};

// ---------------------------------------------------------------------------
// 7. Sylphy (希露菲 · Chibi 3 Long Elf Ears & Braided Belt) — 16×16
// ---------------------------------------------------------------------------

const CHIBI_SYLPHY: SpriteBank = SpriteBank {
    idle0: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".wwwwwwwwwwwww..",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        "......kkk.......",
        ".....flklf......",
        "......bbb.......",
        "......b.b.......",
        "................",
        "....hhhhhhh.....",
    ],
    idle1: &[
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        "......kkk.......",
        ".....flklf......",
        "......bbb.......",
        "......b.b.......",
        "................",
        "....hhhhhhh.....",
    ],
    blink: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".wwwwwwwwwwwww..",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sfffffffffffss.",
        ".sffkfffffkffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        "......kkk.......",
        ".....flklf......",
        "......bbb.......",
        "......b.b.......",
        "................",
        "....hhhhhhh.....",
    ],
    typing0: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".wwwwwwwwwwwww..",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkf......",
        "......lkl.......",
        "......bbb.......",
        "......b.b.......",
        "................",
        "....hhhhhhh.....",
    ],
    typing1: &[
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        "......kkk.......",
        ".....flklf......",
        "......bbb.......",
        "......b.b.......",
        "................",
        "....hhhhhhh.....",
    ],
    happy0: &[
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".wwwwwwwwwwwww..",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkf......",
        "......lkl.......",
        "......bbb.......",
        "......b.b.......",
        "................",
        "................",
        "................",
        "....hhhhhhh.....",
    ],
    happy1: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".wwwwwwwwwwwww..",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        "......kkk.......",
        ".....flklf......",
        "......bbb.......",
        "......b.b.......",
        "......b.b.......",
        "................",
        "...hhhhhhhhh....",
    ],
    pet0: &[
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sfffffffffffss.",
        ".sfpkfffffkpss..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        "......kkk.......",
        ".....flklf......",
        "......bbb.......",
        "......b.b.......",
        "................",
        "...hhhhhhhhh....",
    ],
    pet1: &[
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sfffffffffffss.",
        ".sfpkfffffkpss..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        "......kkk.......",
        ".....flklf......",
        "......bbb.......",
        "......b.b.......",
        "................",
        "....hhhhhhh.....",
    ],
    feed0: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".wwwwwwwwwwwww..",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        "......kkk.gg....",
        ".....flklfgg....",
        "......bbb.......",
        "......b.b.......",
        "................",
        "....hhhhhhh.....",
    ],
    feed1: &[
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sfffffffffffss.",
        ".sfpkfffffkpss..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        "......kkk.g.....",
        ".....flklf......",
        "......bbb.......",
        "......b.b.......",
        "................",
        "....hhhhhhh.....",
    ],
    drag0: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".wwwwwwwwwwwww..",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....fkkkf......",
        "......lkl.......",
        "......bbb.......",
        ".....b...b......",
        "................",
        "................",
    ],
    drag1: &[
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".wwwwwwwwwwwww..",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sffefffffeffs..",
        ".sffefffffeffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        "......kkk.......",
        ".....flklf......",
        "......bbb.......",
        "......b.b.......",
        "................",
        "................",
    ],
    yawn: &[
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        ".swwwwwwwwwwws..",
        "ffswfffffffwsff.",
        ".sfffffffffffss.",
        ".sffkfffffkffs..",
        ".ssfppfffppfss..",
        "..sswfffffwss...",
        "......kkk.......",
        ".....flklf......",
        "......bbb.......",
        "......b.b.......",
        "................",
        "....hhhhhhh.....",
    ],
    sleep0: &[
        "................",
        "................",
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        "ffswfffffffwsff.",
        ".sfffffffffffss.",
        ".sffkfffffkffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....flklf......",
        "...ss.bbb.ss....",
        "....sssssss.....",
        "................",
        "...hhhhhhhhh....",
    ],
    sleep1: &[
        "................",
        "................",
        "................",
        "................",
        ".......wl.......",
        "...wwwwwwwww....",
        "..wwlllllllww...",
        "ffswfffffffwsff.",
        ".sffkfffffkffs..",
        ".ssfpfffffpfss..",
        "..sswfffffwss...",
        ".....flklf......",
        "...ss.bbb.ss....",
        "....sssssss.....",
        "................",
        "...hhhhhhhhh....",
    ],
};

// ---------------------------------------------------------------------------
// Emotion Symbols
// ---------------------------------------------------------------------------

const SYM_HEART: &[&str] = &[".r.r.", "rrrrr", ".rrr.", "..r.."];

const SYM_STAR: &[&str] = &["..s..", ".sws.", "swwws", ".sws.", "..s.."];

const SYM_SUN: &[&str] = &["..y..", ".ywy.", "ywwwy", ".ywy.", "..y.."];

const SYM_SPOUT_0: &[&str] = &["..c.c..", ".c.w.c.", "...c...", "...c..."];

const SYM_SPOUT_1: &[&str] = &[".c...c.", "c.w.w.c", "..c.c..", "...c..."];

const SYM_FROST: &[&str] = &["..a..", ".awa.", "awwwa", ".awa.", "..a.."];

const SYM_NOTE: &[&str] = &["..yy.", "..y.y", "..y..", "yyy..", "yy..."];

const SYM_BANG: &[&str] = &["r", "r", ".", "r"];

const SYM_ZZZ: &[&str] = &["kkk", ".k.", "kkk"];

// ---------------------------------------------------------------------------
// Habitat Props (8脳9)
// ---------------------------------------------------------------------------

const PROP_COFFEE_0: &[&str] = &[
    "..m..m..", "...m..m.", "..m..m..", ".ttnnnt.", ".ttttttt", ".ttttT.t", ".ttttttt", "..TTTT..",
    ".hhhhhh.",
];

const PROP_COFFEE_1: &[&str] = &[
    "...m..m.", "..m..m..", "...m..m.", ".ttnnnt.", ".ttttttt", ".ttttT.t", ".ttttttt", "..TTTT..",
    ".hhhhhh.",
];

const PROP_COFFEE_BURST: &[&str] = &[
    ".m.m.m..", "..m.m.m.", ".m.m.m..", ".ttnnnt.", ".ttttttt", ".ttttT.t", ".ttttttt", "..TTTT..",
    ".hhhhhh.",
];

/// Refined Book Prop (涔?1 路 閿欒惤绮捐涔﹀爢): left spines, open white pages, gold bookmark.
const PROP_BOOKS: &[&str] = &[
    "........", "........", ".PPPPPP.", ".pwwwwy.", "..BBBBBB", "..bwwwww", "ggggggg.", "Gwwwwww.",
    ".hhhhhh.",
];

const PROP_BOOKS_ACTIVE: &[&str] = &[
    "........", ".PPPPPP.", ".pwwwwy.", "........", "..BBBBBB", "..bwwwww", "ggggggg.", "Gwwwwww.",
    ".hhhhhh.",
];

const PROP_PLANT: &[&str] = &[
    "........", "...gg...", "..gGgg..", ".ggGgg..", "..gGggg.", "..nnnn..", "..nnnn..", "...nn...",
    "..hhhh..",
];

const PROP_PLANT_ACTIVE: &[&str] = &[
    "...ry...", "...gg...", "..gGgg..", ".ggGgg..", "..gGggg.", "..nnnn..", "..nnnn..", "...nn...",
    "..hhhh..",
];

const PROP_LAMP_0: &[&str] = &[
    "..yyyy..", ".yyVVyy.", ".yVVVVy.", "..yyyy..", "...TT...", "...TT...", "..zzzz..", ".zzzzzz.",
    ".hhhhhh.",
];

const PROP_LAMP_1: &[&str] = &[
    "..yVVy..", ".yVVVVy.", ".yVVVVy.", "..yyyy..", "...TT...", "...TT...", "..zzzz..", ".zzzzzz.",
    ".hhhhhh.",
];

const PROP_LAMP_OFF: &[&str] = &[
    "..TTTT..", ".TTttTT.", ".TttttT.", "..TTTT..", "...TT...", "...TT...", "..zzzz..", ".zzzzzz.",
    ".hhhhhh.",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_species_frames_match_grid_dimensions() {
        for style in PetStyle::ALL {
            let expected_h = style.grid_height();
            for species in PetSpecies::ALL {
                let bank = species_bank(species, style);
                let frames = [
                    bank.idle0,
                    bank.idle1,
                    bank.blink,
                    bank.typing0,
                    bank.typing1,
                    bank.happy0,
                    bank.happy1,
                    bank.pet0,
                    bank.pet1,
                    bank.feed0,
                    bank.feed1,
                    bank.drag0,
                    bank.drag1,
                    bank.yawn,
                    bank.sleep0,
                    bank.sleep1,
                ];
                for (idx, frame) in frames.iter().enumerate() {
                    assert_eq!(
                        frame.len(),
                        expected_h,
                        "{style:?} {species:?} frame #{idx} height mismatch"
                    );
                    for (row_idx, row) in frame.iter().enumerate() {
                        assert_eq!(
                            row.len(),
                            PET_GRID_W,
                            "{style:?} {species:?} frame #{idx} row {row_idx} width mismatch: {row:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn all_prop_frames_match_grid_dimensions() {
        for prop in [
            PROP_COFFEE_0,
            PROP_COFFEE_1,
            PROP_COFFEE_BURST,
            PROP_BOOKS,
            PROP_BOOKS_ACTIVE,
            PROP_PLANT,
            PROP_PLANT_ACTIVE,
            PROP_LAMP_0,
            PROP_LAMP_1,
            PROP_LAMP_OFF,
        ] {
            assert_eq!(prop.len(), PROP_GRID_H);
            for row in prop {
                assert_eq!(row.len(), PROP_GRID_W);
            }
        }
    }

    #[test]
    fn species_ids_round_trip() {
        for species in PetSpecies::ALL {
            assert_eq!(PetSpecies::from_id(species.id()), Some(species));
        }
        assert_eq!(PetSpecies::from_id("unknown"), None);
    }

    #[test]
    fn idle_transitions_through_yawn_and_sleep_to_zero_fps_dormant() {
        let mut pet = PetState::new(0);
        assert_eq!(pet.tick_mode(true, true), TickMode::Active);

        pet.step_tick(DOZE_AFTER_MS - 1);
        assert_eq!(pet.mood, PetMood::Idle);

        pet.step_tick(DOZE_AFTER_MS);
        assert!(matches!(pet.mood, PetMood::Yawn { .. }));
        assert_eq!(pet.tick_mode(true, true), TickMode::Active);

        let sleep_start = DOZE_AFTER_MS + YAWN_MS;
        pet.step_tick(sleep_start);
        assert!(matches!(pet.mood, PetMood::Sleep { .. }));
        assert_eq!(pet.tick_mode(true, true), TickMode::Sleep);

        pet.step_tick(sleep_start + DORMANT_AFTER_SLEEP_MS);
        assert_eq!(pet.mood, PetMood::Dormant);
        assert_eq!(pet.tick_mode(true, true), TickMode::Off);

        pet.on_typing(sleep_start + DORMANT_AFTER_SLEEP_MS + 500);
        assert!(matches!(pet.mood, PetMood::Writing { .. }));
        assert_eq!(pet.tick_mode(true, true), TickMode::Active);
    }

    #[test]
    fn hidden_or_inactive_window_pauses_ticks() {
        let pet = PetState::new(0);
        assert_eq!(pet.tick_mode(false, true), TickMode::Off);
        assert_eq!(pet.tick_mode(true, false), TickMode::Off);
    }

    #[test]
    fn drag_and_drop_bounces_then_settles_on_floor() {
        let mut pet = PetState::new(0);
        pet.begin_drag(10);
        pet.drag_to(-80.0, -90.0, 200.0);
        assert_eq!(pet.offset_x, -80.0);
        assert_eq!(pet.offset_y, -90.0);

        pet.end_drag(-60.0, 0.0, 20);
        assert!(pet.airborne);
        assert_eq!(pet.tick_mode(true, true), TickMode::Physics);

        for _ in 0..240 {
            if !pet.step_physics(0.016, 200.0) {
                break;
            }
        }
        assert!(!pet.airborne);
        assert_eq!(pet.offset_y, 0.0);
        assert!(pet.offset_x >= -200.0 && pet.offset_x <= 0.0);
    }

    #[test]
    fn habitat_prop_follows_time_of_day() {
        assert_eq!(HabitatProp::for_hour(8), HabitatProp::Coffee);
        assert_eq!(HabitatProp::for_hour(14), HabitatProp::Books);
        assert_eq!(HabitatProp::for_hour(19), HabitatProp::Plant);
        assert_eq!(HabitatProp::for_hour(22), HabitatProp::Lamp);
        assert_eq!(HabitatProp::for_hour(3), HabitatProp::Lamp);
        assert!(HabitatProp::Lamp.is_glowing());
        assert!(!HabitatProp::Coffee.is_glowing());
    }

    #[test]
    fn render_runs_works_for_every_species() {
        for species in PetSpecies::ALL {
            let mut pet = PetState::for_species(species, 0, 0.0);
            pet.on_celebrate(10);
            let runs = pet.render_runs(true);
            assert!(!runs.is_empty());
            assert!(runs.iter().any(|r| r.len > 1));
        }
    }

    #[test]
    fn stacking_snaps_tower_and_option_b_detach_drops_riders() {
        let mut pets = vec![
            PetState::for_species(PetSpecies::Gemini, 0, 0.0),
            PetState::for_species(PetSpecies::Claude, 0, -60.0),
            PetState::for_species(PetSpecies::Whale, 0, -120.0),
        ];

        // Lift Claude over Gemini and release gently -> snaps onto Gemini.
        pets[1].drag_to(-5.0, -35.0, 200.0);
        let host = try_snap_stack(&mut pets, PetSpecies::Claude, 10.0, 10.0, 100);
        assert_eq!(host, Some(PetSpecies::Gemini));
        assert_eq!(pets[1].stacked_on, Some(PetSpecies::Gemini));
        assert_eq!(pets[1].offset_y, -STACK_STEP_Y);

        // Stack Whale on top of Claude (3 high).
        pets[2].drag_to(0.0, -STACK_STEP_Y * 2.0 - 5.0, 200.0);
        let host2 = try_snap_stack(&mut pets, PetSpecies::Whale, 0.0, 0.0, 200);
        assert_eq!(host2, Some(PetSpecies::Claude));
        assert_eq!(stack_depth(&pets, PetSpecies::Whale), 2);

        // Detach Gemini (bottom) -> Claude and Whale both detach and become airborne (Option B).
        detach_stack(&mut pets, PetSpecies::Gemini, 300);
        assert_eq!(pets[1].stacked_on, None);
        assert_eq!(pets[2].stacked_on, None);
        assert!(pets[1].airborne);
        assert!(pets[2].airborne);
    }

    #[test]
    fn strolling_and_encounters_trigger_bump_and_greet() {
        let mut pets = vec![
            PetState::for_species(PetSpecies::Gemini, 0, -40.0),
            PetState::for_species(PetSpecies::Claude, 0, -60.0),
        ];
        // Both walking close together -> gentle bump (`Bang` + `Star`).
        pets[0].mood = PetMood::Walk {
            until_ms: 5_000,
            dir: -1,
        };
        pets[1].mood = PetMood::Walk {
            until_ms: 5_000,
            dir: 1,
        };
        step_roster_ecology(&mut pets, 0.1, 1_000, 300.0);
        assert!(matches!(
            pets[0].mood,
            PetMood::Happy {
                emotion: Emotion::Bang,
                ..
            }
        ));
        assert!(matches!(
            pets[1].mood,
            PetMood::Happy {
                emotion: Emotion::Star,
                ..
            }
        ));

        // After cooldown, one walking past an idle pet -> friendly greet (`Note` + `Heart`).
        pets[0].mood = PetMood::Walk {
            until_ms: 12_000,
            dir: -1,
        };
        pets[1].mood = PetMood::Idle;
        step_roster_ecology(&mut pets, 0.1, 6_000, 300.0);
        assert!(matches!(
            pets[0].mood,
            PetMood::Happy {
                emotion: Emotion::Note,
                ..
            }
        ));
        assert!(matches!(
            pets[1].mood,
            PetMood::Happy {
                emotion: Emotion::Heart,
                ..
            }
        ));
    }

    #[test]
    fn habitat_prop_mode_and_lamp_toggle_work() {
        for mode in HabitatPropMode::ALL {
            assert_eq!(HabitatPropMode::from_id(mode.id()), Some(mode));
        }
        assert_eq!(HabitatPropMode::Off.resolve_for_hour(14), None);
        assert_eq!(
            HabitatPropMode::Lamp.resolve_for_hour(14),
            Some(HabitatProp::Lamp)
        );
        let mut state = PropState::default();
        assert!(state.is_glowing(HabitatProp::Lamp));
        state.on_click(HabitatProp::Lamp, 500);
        assert!(!state.is_glowing(HabitatProp::Lamp));
        assert!(state.is_reacting(600));
        assert!(!state.is_reacting(500 + PROP_REACT_MS));
    }

    #[test]
    fn pet_lands_on_ledge_when_dropped_above_it() {
        let ledge = PerchLedge {
            id: 42,
            left_x: -260.0,
            right_x: -80.0,
            y: -180.0,
        };
        let mut pet = PetState::for_species(PetSpecies::Gemini, 0, -150.0);
        pet.begin_drag(10);
        pet.drag_to_bounded(-150.0, -240.0, 500.0, 600.0);
        pet.end_drag(0.0, 0.0, 20);
        assert!(pet.airborne);

        for _ in 0..120 {
            if !pet.step_physics_with_ledges(1.0 / 60.0, 500.0, 600.0, &[ledge]) {
                break;
            }
        }
        assert!(!pet.airborne);
        assert_eq!(pet.perch_id, Some(42));
        assert!((pet.offset_y - ledge.y).abs() < 0.01);
    }

    #[test]
    fn perched_pet_follows_gentle_scroll_and_hops_on_fast_scroll() {
        let mut ledge = PerchLedge {
            id: 7,
            left_x: -240.0,
            right_x: -60.0,
            y: -160.0,
        };
        let mut pets = vec![PetState::for_species(PetSpecies::Claude, 0, -140.0)];
        pets[0].perch_id = Some(7);
        pets[0].offset_y = ledge.y;

        // Gentle scroll moves ledge up by 8px over 16ms (500 px/s < threshold): stays glued.
        ledge.y -= 8.0;
        assert!(sync_perches(&mut pets, &[ledge], -8.0, 0.016, true));
        assert!(!pets[0].airborne);
        assert_eq!(pets[0].perch_id, Some(7));
        assert!((pets[0].offset_y - ledge.y).abs() < 0.01);

        // Fast scroll (> 900 px/s): triggers a gentle inertia hop.
        ledge.y -= 32.0;
        assert!(sync_perches(&mut pets, &[ledge], -32.0, 0.016, true));
        assert!(pets[0].airborne);
        assert!(pets[0].vy < 0.0);
        assert_eq!(pets[0].perch_id, None);
    }

    #[test]
    fn perched_pet_hops_off_when_ledge_leaves_viewport() {
        let mut pets = vec![PetState::for_species(PetSpecies::Whale, 0, -120.0)];
        pets[0].perch_id = Some(99);
        pets[0].offset_y = -200.0;

        assert!(sync_perches(&mut pets, &[], -20.0, 0.016, true));
        assert!(pets[0].airborne);
        assert_eq!(pets[0].perch_id, None);
        assert_eq!(pets[0].ignore_perch_id, Some(99));
        assert!(pets[0].vy < 0.0);
    }

    #[test]
    fn perched_pet_strolls_within_ledge_bounds() {
        let ledge = PerchLedge {
            id: 11,
            left_x: -200.0,
            right_x: -120.0,
            y: -150.0,
        };
        let mut pets = vec![PetState::for_species(PetSpecies::Gpt, 0, -122.0)];
        pets[0].perch_id = Some(11);
        pets[0].offset_y = ledge.y;
        pets[0].mood = PetMood::Walk {
            until_ms: 5_000,
            dir: 1,
        };

        step_roster_ecology_with_ledges(&mut pets, 0.25, 1_000, 500.0, 600.0, &[ledge], true);
        assert!(pets[0].offset_x <= ledge.right_x);
        assert!(matches!(pets[0].mood, PetMood::Walk { dir: -1, .. }));
    }

    #[test]
    fn autonomous_jump_launches_and_lands_on_ledge() {
        let ledge = PerchLedge {
            id: 55,
            left_x: -260.0,
            right_x: -80.0,
            y: -140.0,
        };
        let mut pets = vec![PetState::for_species(PetSpecies::Eris, 0, -150.0)];
        pets[0].next_perch_ms = 1_000;
        pets[0].next_stroll_ms = 99_000;

        step_roster_ecology_with_ledges(&mut pets, 0.016, 1_500, 500.0, 600.0, &[ledge], true);
        assert!(pets[0].airborne);
        assert!(pets[0].vy < -200.0);

        for _ in 0..180 {
            if !pets[0].step_physics_with_ledges(1.0 / 60.0, 500.0, 600.0, &[ledge]) {
                break;
            }
        }
        assert!(!pets[0].airborne);
        assert_eq!(pets[0].perch_id, Some(55));
        assert!((pets[0].offset_y - ledge.y).abs() < 0.01);
    }

    #[test]
    fn autonomous_jump_from_far_left_and_right_in_fullscreen_lands_on_centered_block() {
        let max_travel_x = 1_600.0;
        let max_lift_y = 760.0;
        let cases = [
            // Low block, pet at far left
            (
                -1_600.0,
                PerchLedge {
                    id: 1,
                    left_x: -980.0,
                    right_x: -360.0,
                    y: -60.0,
                },
            ),
            // Mid-height block, pet at far left
            (
                -1_600.0,
                PerchLedge {
                    id: 2,
                    left_x: -980.0,
                    right_x: -360.0,
                    y: -340.0,
                },
            ),
            // High block close to viewport ceiling, pet at far left
            (
                -1_600.0,
                PerchLedge {
                    id: 3,
                    left_x: -980.0,
                    right_x: -360.0,
                    y: -740.0,
                },
            ),
            // Narrow block, pet at far left
            (
                -1_600.0,
                PerchLedge {
                    id: 4,
                    left_x: -720.0,
                    right_x: -708.0,
                    y: -260.0,
                },
            ),
            // Centered block, pet at far right
            (
                0.0,
                PerchLedge {
                    id: 5,
                    left_x: -980.0,
                    right_x: -360.0,
                    y: -280.0,
                },
            ),
        ];

        for (start_x, ledge) in cases {
            let mut pets = vec![PetState::for_species(PetSpecies::Roxy, 0, start_x)];
            pets[0].next_perch_ms = 1_000;
            pets[0].next_stroll_ms = 99_000;

            step_roster_ecology_with_ledges(
                &mut pets,
                0.016,
                1_500,
                max_travel_x,
                max_lift_y,
                &[ledge],
                true,
            );
            assert!(pets[0].airborne, "case {} should launch", ledge.id);
            assert!(
                pets[0].perch_jump,
                "case {} should mark perch_jump",
                ledge.id
            );

            for _ in 0..240 {
                if !pets[0].step_physics_with_ledges(1.0 / 60.0, max_travel_x, max_lift_y, &[ledge])
                {
                    break;
                }
            }
            assert!(
                !pets[0].airborne,
                "case {} should settle after jumping",
                ledge.id
            );
            assert!(
                !pets[0].perch_jump,
                "case {} should clear perch_jump",
                ledge.id
            );
            assert_eq!(
                pets[0].perch_id,
                Some(ledge.id),
                "case {} from x={start_x} failed to land on ledge {:?}",
                ledge.id,
                ledge
            );
            assert!((pets[0].offset_y - ledge.y).abs() < 0.01);
            assert!(pets[0].offset_x >= ledge.left_x && pets[0].offset_x <= ledge.right_x);
        }
    }
}
