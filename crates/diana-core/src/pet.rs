//! UI-free model for Diana's desktop pets (**Gemini**, **Claude**, **大肥鱼**, **GPT**):
//! pixel-art sprite frames, day/night habitat props, animation & sleep state machine,
//! and multi-pet drag/bounce physics.

use chrono::Timelike as _;

/// Logical pixel width of every pet sprite grid.
pub const PET_GRID_W: usize = 16;
/// Logical pixel height of every pet sprite grid.
pub const PET_GRID_H: usize = 12;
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

/// Gravity acceleration in logical px/s² when dropped from a drag.
const GRAVITY: f32 = 1_650.0;
/// Restitution factor on landing bounce.
const BOUNCE_DAMPING: f32 = 0.34;
/// Minimum downward speed required to bounce again.
const MIN_BOUNCE_VY: f32 = 95.0;
/// Horizontal drag factor per second while airborne.
const AIR_FRICTION: f32 = 2.8;
/// Maximum height (negative Y) a pet can be lifted above its resting rail.
pub const MAX_LIFT_PX: f32 = 160.0;

/// Supported desktop pet species in Diana.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PetSpecies {
    /// Starlight cat (C1 no-bow clean version).
    Gemini,
    /// Sunburst terracotta crab (Crab 1 classic version).
    Claude,
    /// Clean ahoge chubby whale (Whale 2 — 大肥鱼).
    Whale,
    /// Spread-wing frost-white dragon (GPT 2).
    Gpt,
}

impl PetSpecies {
    /// All built-in species in display order.
    pub const ALL: [Self; 4] = [Self::Gemini, Self::Claude, Self::Whale, Self::Gpt];

    /// Stable identifier saved in `config.toml`.
    pub fn id(self) -> &'static str {
        match self {
            Self::Gemini => "gemini",
            Self::Claude => "claude",
            Self::Whale => "whale",
            Self::Gpt => "gpt",
        }
    }

    /// Parses a species ID from `config.toml`.
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "gemini" => Some(Self::Gemini),
            "claude" => Some(Self::Claude),
            "whale" => Some(Self::Whale),
            "gpt" => Some(Self::Gpt),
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
        }
    }

    /// Initial phase offset in ticks so co-present pets breathe naturally out of lockstep.
    pub fn initial_tick_offset(self) -> u64 {
        match self {
            Self::Gemini => 0,
            Self::Claude => 3,
            Self::Whale => 7,
            Self::Gpt => 11,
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
    Zzz,
}

/// Small pixel prop placed beside the pets, chosen from the local time of day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HabitatProp {
    /// 06:00–11:59: steaming morning coffee cup.
    Coffee,
    /// 12:00–17:59: mini stack of notebooks.
    Books,
    /// 18:00–20:59: small potted succulent.
    Plant,
    /// 21:00–05:59: warm glowing desk lamp.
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
    }

    /// Updates position while being dragged.
    pub fn drag_to(&mut self, offset_x: f32, offset_y: f32, max_travel_x: f32) {
        let lo_x = -max_travel_x.max(0.0);
        self.offset_x = offset_x.clamp(lo_x, 0.0);
        self.offset_y = offset_y.clamp(-MAX_LIFT_PX, 0.0);
    }

    /// Releases a drag with an optional throw velocity (px/s).
    pub fn end_drag(&mut self, vx: f32, vy: f32, now_ms: u64) {
        self.last_activity_ms = now_ms;
        self.mood = PetMood::Idle;
        self.vx = vx.clamp(-650.0, 650.0);
        self.vy = vy.clamp(-650.0, 400.0);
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
            | PetMood::Feeding { until_ms } => {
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
        if !self.airborne {
            return false;
        }
        let dt = dt_secs.clamp(0.001, 0.05);
        let lo_x = -max_travel_x.max(0.0);

        self.vy += GRAVITY * dt;
        self.offset_x += self.vx * dt;
        self.offset_y += self.vy * dt;

        // Horizontal air drag and rail walls
        let drag = (1.0 - AIR_FRICTION * dt).max(0.0);
        self.vx *= drag;
        if self.offset_x < lo_x {
            self.offset_x = lo_x;
            self.vx = -self.vx * 0.45;
        } else if self.offset_x > 0.0 {
            self.offset_x = 0.0;
            self.vx = -self.vx * 0.45;
        }

        // Ceiling clamp
        if self.offset_y < -MAX_LIFT_PX {
            self.offset_y = -MAX_LIFT_PX;
            if self.vy < 0.0 {
                self.vy = 0.0;
            }
        }

        // Floor bounce
        if self.offset_y >= 0.0 {
            self.offset_y = 0.0;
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

    /// Resolves the current sprite frame and optional floating emotion bubble.
    pub fn current_frame(&self) -> (&'static [&'static str], Option<(Emotion, i32)>) {
        let bank = species_bank(self.species);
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

    /// Emits horizontal `PixelRun`s for this pet (and any active emotion bubble) in the
    /// `PET_GRID_W × (PET_GRID_H + BUBBLE_ROWS)` logical canvas.
    pub fn render_runs(&self, dark_theme: bool) -> Vec<PixelRun> {
        let mut runs = Vec::with_capacity(96);
        let (frame, bubble) = self.current_frame();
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

/// Emits horizontal `PixelRun`s for a habitat prop (`PROP_GRID_W × PROP_GRID_H`).
pub fn render_prop_runs(prop: HabitatProp, tick: u64, dark_theme: bool) -> Vec<PixelRun> {
    let mut runs = Vec::with_capacity(40);
    let rows = match prop {
        HabitatProp::Coffee => {
            if (tick / 5).is_multiple_of(2) {
                PROP_COFFEE_0
            } else {
                PROP_COFFEE_1
            }
        }
        HabitatProp::Books => PROP_BOOKS,
        HabitatProp::Plant => PROP_PLANT,
        HabitatProp::Lamp => {
            if (tick / 6).is_multiple_of(2) {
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
        b'P' => 0xd977_57ff,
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
            b'a' => 0x6f84_ffff, // periwinkle-blue top fur
            b'b' => 0x9c78_f7ff, // mid violet fur
            b'c' => 0xe697_ffff, // pastel lavender-pink lower fur
            b'd' => 0x4f5a_c4ff, // deep periwinkle ear/shade
            b'e' => 0xf9a8_d4ff, // pink inner ear & happy blush
            b'L' => 0xec29_7bff, // left eye: ruby pink
            b'R' => 0xf59e_0bff, // right eye: golden amber
            b'w' => 0xf8fa_fcff, // white muzzle, belly, paws & star core
            b's' => 0x8be9_fdff, // crystal star cyan glow
            b'y' => 0xf7d5_77ff, // starlight treat gold
            _ => return None,
        }),
        PetSpecies::Claude => Some(match ch {
            b'o' => 0xe07a_52ff, // warm terracotta orange crab body
            b's' => 0xbf5b_37ff, // shaded terracotta claws/legs
            b'w' => 0xfbf5_ecff, // parchment ivory daisy petals
            b'k' => 0x2e26_23ff, // espresso charcoal ribbon
            b'e' => 0xf9a8_a0ff, // soft peach blush
            b'y' => 0xf6c4_53ff, // sunburst gold daisy center / book emblem
            b'b' => 0x6e2c_26ff, // burgundy leather notebook
            b'E' => 0x1e19_16ff, // crisp dark eyes
            _ => return None,
        }),
        PetSpecies::Whale => Some(match ch {
            b'b' => 0x3b6c_f2ff, // vibrant ocean-cobalt blue whale
            b'd' => 0x263d_82ff, // deep navy tail / fins / shade
            b'l' => 0x70b5_ffff, // sky-blue ribbon & highlight
            b'w' => 0xf8fa_fcff, // crisp white belly
            b's' => 0xcfe2_ffff, // soft ice-blue underside
            b'E' => 0x1318_26ff, // crisp dark eyes
            b'e' => 0xfda4_afff, // soft pink blush
            b'y' => 0xf7d5_77ff, // snack biscuit gold
            _ => return None,
        }),
        PetSpecies::Gpt => Some(match ch {
            b'w' => 0xf4f5_fcff, // frost white belly & ahoge
            b'l' => 0xdadc_f2ff, // soft silver-lavender dragon body
            b's' => 0x9ca1_ccff, // lavender-silver wings & horns
            b'd' => 0x6f75_a8ff, // deeper silver-violet accents
            b'v' => 0x7c6c_f0ff, // violet dragon eyes
            b'p' => 0xf5b8_d8ff, // soft blush
            b'y' => 0xf7d5_77ff, // golden snack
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

fn species_bank(species: PetSpecies) -> &'static SpriteBank {
    match species {
        PetSpecies::Gemini => &BANK_GEMINI,
        PetSpecies::Claude => &BANK_CLAUDE,
        PetSpecies::Whale => &BANK_WHALE,
        PetSpecies::Gpt => &BANK_GPT,
    }
}

// ---------------------------------------------------------------------------
// 1. Gemini (C1 Starlight Cat · No Bow Clean Version) — 16×12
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
// 2. Claude (Crab 1 · Pure Terracotta + Sunburst Daisy) — 16×12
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
// 3. 大肥鱼 (Whale 2 · Clean Ahoge Chubby Whale) — 16×12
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
// 4. GPT (GPT 2 · Spread-Wing Frost-White Dragon) — 16×12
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
// Emotion Symbols
// ---------------------------------------------------------------------------

const SYM_HEART: &[&str] = &[".r.r.", "rrrrr", ".rrr.", "..r.."];

const SYM_STAR: &[&str] = &["..s..", ".sws.", "swwws", ".sws.", "..s.."];

const SYM_SUN: &[&str] = &["..y..", ".ywy.", "ywwwy", ".ywy.", "..y.."];

const SYM_SPOUT_0: &[&str] = &["..c.c..", ".c.w.c.", "...c...", "...c..."];

const SYM_SPOUT_1: &[&str] = &[".c...c.", "c.w.w.c", "..c.c..", "...c..."];

const SYM_FROST: &[&str] = &["..a..", ".awa.", "awwwa", ".awa.", "..a.."];

const SYM_ZZZ: &[&str] = &["kkk", ".k.", "kkk"];

// ---------------------------------------------------------------------------
// Habitat Props (8×9)
// ---------------------------------------------------------------------------

const PROP_COFFEE_0: &[&str] = &[
    "..m..m..", "...m..m.", "..m..m..", ".ttnnnt.", ".ttttttt", ".ttttT.t", ".ttttttt", "..TTTT..",
    ".hhhhhh.",
];

const PROP_COFFEE_1: &[&str] = &[
    "...m..m.", "..m..m..", "...m..m.", ".ttnnnt.", ".ttttttt", ".ttttT.t", ".ttttttt", "..TTTT..",
    ".hhhhhh.",
];

const PROP_BOOKS: &[&str] = &[
    "........", "........", "..PPyP..", ".PPwwPP.", ".BBBBBB.", ".BwwwwB.", "gggggggg", "GwwwwwwG",
    "hhhhhhhh",
];

const PROP_PLANT: &[&str] = &[
    "........", "...gg...", "..gGgg..", ".ggGgg..", "..gGggg.", "..nnnn..", "..nnnn..", "...nn...",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_species_frames_match_grid_dimensions() {
        for species in PetSpecies::ALL {
            let bank = species_bank(species);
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
                    PET_GRID_H,
                    "{species:?} frame #{idx} height mismatch"
                );
                for (row_idx, row) in frame.iter().enumerate() {
                    assert_eq!(
                        row.len(),
                        PET_GRID_W,
                        "{species:?} frame #{idx} row {row_idx} width mismatch: {row:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn all_prop_frames_match_grid_dimensions() {
        for prop in [
            PROP_COFFEE_0,
            PROP_COFFEE_1,
            PROP_BOOKS,
            PROP_PLANT,
            PROP_LAMP_0,
            PROP_LAMP_1,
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
}
