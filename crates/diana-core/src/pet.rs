//! UI-free model for Diana's desktop pet (**Gemini**, the starlight cat):
//! pixel-art sprite frames, day/night habitat props, animation & sleep state machine,
//! and simple drag/bounce physics.

use chrono::Timelike as _;

/// Logical pixel width of the pet sprite grid.
pub const PET_GRID_W: usize = 16;
/// Logical pixel height of the pet sprite grid.
pub const PET_GRID_H: usize = 12;
/// Extra logical rows reserved above the pet for emotion bubbles (`heart`, `star`, `Zzz`).
pub const BUBBLE_ROWS: usize = 5;
/// Logical pixel width of a habitat prop sprite.
pub const PROP_GRID_W: usize = 8;
/// Logical pixel height of a habitat prop sprite.
pub const PROP_GRID_H: usize = 9;

/// Idle time before Gemini yawns and curls up to sleep (45 s).
pub const DOZE_AFTER_MS: u64 = 45_000;
/// Time spent softly breathing in `Sleep` before entering `0fps` `Dormant` mode (25 s).
pub const DORMANT_AFTER_SLEEP_MS: u64 = 25_000;
/// Duration of the yawn transition before entering `Sleep`.
pub const YAWN_MS: u64 = 1_200;
/// How long typing keeps Gemini in the `Writing` pose after the last edit.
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
/// Maximum height (negative Y) the pet can be lifted above its resting rail.
pub const MAX_LIFT_PX: f32 = 160.0;

/// A single horizontal run of identical-color pixels in logical grid coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRun {
    pub x: i32,
    pub y: i32,
    pub len: usize,
    /// Packed `0xRRGGBBAA` color.
    pub rgba: u32,
}

/// Floating emotion icon shown above the pet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emotion {
    Heart,
    Star,
    Zzz,
}

/// Small pixel prop placed beside Gemini, chosen from the local time of day.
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
}

/// Current behavioral state of Gemini.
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

/// Complete UI-free state of Gemini (animation, sleep lifecycle, and drag/bounce physics).
#[derive(Clone, Debug)]
pub struct PetState {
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
        Self {
            mood: PetMood::Idle,
            tick: 0,
            last_activity_ms: now_ms,
            offset_x: 0.0,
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

    /// Wakes Gemini if sleeping/dormant and marks recent user activity.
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
            emotion: Emotion::Star,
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

    /// Called after holding the pointer on Gemini for a gentle pet.
    pub fn on_pet(&mut self, now_ms: u64) {
        self.touch_activity(now_ms);
        self.mood = PetMood::Petting {
            until_ms: now_ms.saturating_add(PETTING_MS),
        };
    }

    /// Called on right-click to feed a starlight treat.
    pub fn on_feed(&mut self, now_ms: u64) {
        self.touch_activity(now_ms);
        self.mood = PetMood::Feeding {
            until_ms: now_ms.saturating_add(FEEDING_MS),
        };
    }

    /// Starts dragging Gemini with the pointer.
    pub fn begin_drag(&mut self, now_ms: u64) {
        self.touch_activity(now_ms);
        self.mood = PetMood::Dragging;
        self.airborne = false;
        self.vx = 0.0;
        self.vy = 0.0;
    }

    /// Updates Gemini's position while being dragged.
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

    /// Resolves the current pet sprite frame and optional floating emotion bubble.
    pub fn current_frame(&self) -> (&'static [&'static str], Option<(Emotion, i32)>) {
        let t = self.tick;
        match self.mood {
            PetMood::Idle => {
                if t % 36 == 35 {
                    (FRAME_BLINK, None)
                } else if (t / 6).is_multiple_of(2) {
                    (FRAME_IDLE_0, None)
                } else {
                    (FRAME_IDLE_1, None)
                }
            }
            PetMood::Writing { .. } => {
                if (t / 2).is_multiple_of(2) {
                    (FRAME_TYPING_0, None)
                } else {
                    (FRAME_TYPING_1, None)
                }
            }
            PetMood::Happy { emotion, .. } => {
                let bob = if (t / 2).is_multiple_of(2) { 0 } else { 1 };
                let frame = if bob == 0 {
                    FRAME_HAPPY_0
                } else {
                    FRAME_HAPPY_1
                };
                (frame, Some((emotion, bob)))
            }
            PetMood::Petting { .. } => {
                let bob = if (t / 3).is_multiple_of(2) { 0 } else { 1 };
                let frame = if bob == 0 { FRAME_PET_0 } else { FRAME_PET_1 };
                (frame, Some((Emotion::Heart, bob)))
            }
            PetMood::Feeding { .. } => {
                let bob = if (t / 3).is_multiple_of(2) { 0 } else { 1 };
                let frame = if bob == 0 { FRAME_FEED_0 } else { FRAME_FEED_1 };
                (frame, Some((Emotion::Heart, bob)))
            }
            PetMood::Dragging => {
                let frame = if (t / 2).is_multiple_of(2) {
                    FRAME_DRAG_0
                } else {
                    FRAME_DRAG_1
                };
                (frame, None)
            }
            PetMood::Yawn { .. } => (FRAME_YAWN, None),
            PetMood::Sleep { .. } => {
                let bob = if (t / 3).is_multiple_of(2) { 1 } else { 0 };
                let frame = if bob == 1 {
                    FRAME_SLEEP_0
                } else {
                    FRAME_SLEEP_1
                };
                (frame, Some((Emotion::Zzz, bob)))
            }
            PetMood::Dormant => (FRAME_SLEEP_0, None),
        }
    }

    /// Emits horizontal `PixelRun`s for Gemini (and any active emotion bubble) in the
    /// `PET_GRID_W × (PET_GRID_H + BUBBLE_ROWS)` logical canvas.
    pub fn render_runs(&self, dark_theme: bool) -> Vec<PixelRun> {
        let mut runs = Vec::with_capacity(96);
        let (frame, bubble) = self.current_frame();
        emit_sprite_runs(frame, 0, BUBBLE_ROWS as i32, dark_theme, &mut runs);
        if let Some((emotion, dy)) = bubble {
            match emotion {
                Emotion::Heart => emit_sprite_runs(SYM_HEART, 5, dy, dark_theme, &mut runs),
                Emotion::Star => emit_sprite_runs(SYM_STAR, 5, dy, dark_theme, &mut runs),
                Emotion::Zzz => emit_sprite_runs(SYM_ZZZ, 12, 1 + dy, dark_theme, &mut runs),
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
    emit_sprite_runs(rows, 0, 0, dark_theme, &mut runs);
    runs
}

/// Resolves a palette character to packed `0xRRGGBBAA`.
pub fn palette_rgba(ch: u8, dark_theme: bool) -> Option<u32> {
    Some(match ch {
        // Gemini (C1 Starlight Cat · No Bow Clean Version)
        b'a' => 0x6f84_ffff, // periwinkle-blue top fur
        b'b' => 0x9c78_f7ff, // mid violet fur
        b'c' => 0xe697_ffff, // pastel lavender-pink lower fur
        b'd' => 0x4f5a_c4ff, // deep periwinkle ear/shade
        b'e' => 0xf9a8_d4ff, // pink inner ear & happy blush
        b'L' => 0xec29_7bff, // left eye: ruby pink heterochromia
        b'R' => 0xf59e_0bff, // right eye: golden amber heterochromia
        b'w' => 0xf8fa_fcff, // white muzzle, belly, paws & star core
        b's' => 0x8be9_fdff, // crystal star cyan glow
        b'r' => 0xf43f_5eff, // heart ruby
        b'y' => 0xf7d5_77ff, // warm gold (star treat / lamp glow)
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
        // Habitat prop colors
        b'm' => {
            if dark_theme {
                0x94a3_b888
            } else {
                0x6474_8b77
            }
        } // coffee steam
        b'n' => 0x8b5e_3cff, // coffee / terracotta pot
        b'g' => 0x52b7_88ff, // succulent green
        b'G' => 0x2d6a_4fff, // succulent shadow
        b't' => 0xcbd5_e1ff, // mug ceramic
        b'T' => 0x94a3_b8ff, // mug shade / lamp stand
        b'B' => 0x5b8f_b9ff, // blue book cover
        b'P' => 0xd977_57ff, // warm book cover
        b'V' => 0xfff3_c4ff, // lamp bright bulb core
        b'z' => 0x4755_69ff, // lamp base
        _ => return None,
    })
}

/// Converts a row-based pixel sprite into merged horizontal `PixelRun`s.
fn emit_sprite_runs(rows: &[&str], ox: i32, oy: i32, dark_theme: bool, out: &mut Vec<PixelRun>) {
    for (ry, row) in rows.iter().enumerate() {
        let bytes = row.as_bytes();
        let mut rx = 0;
        while rx < bytes.len() {
            let Some(rgba) = palette_rgba(bytes[rx], dark_theme) else {
                rx += 1;
                continue;
            };
            let start = rx;
            rx += 1;
            while rx < bytes.len() && palette_rgba(bytes[rx], dark_theme) == Some(rgba) {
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

// ---------------------------------------------------------------------------
// Gemini (C1 Starlight Cat · No Bow Clean Version) — 16×12 Pixel Frames
// ---------------------------------------------------------------------------

const FRAME_IDLE_0: &[&str] = &[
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
];

const FRAME_IDLE_1: &[&str] = &[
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
];

const FRAME_BLINK: &[&str] = &[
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
];

const FRAME_TYPING_0: &[&str] = &[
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
];

const FRAME_TYPING_1: &[&str] = &[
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
];

const FRAME_HAPPY_0: &[&str] = &[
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
];

const FRAME_HAPPY_1: &[&str] = &[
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
];

const FRAME_PET_0: &[&str] = &[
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
];

const FRAME_PET_1: &[&str] = &[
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
];

const FRAME_FEED_0: &[&str] = &[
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
];

const FRAME_FEED_1: &[&str] = &[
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
];

const FRAME_DRAG_0: &[&str] = &[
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
];

const FRAME_DRAG_1: &[&str] = &[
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
];

const FRAME_YAWN: &[&str] = &[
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
];

const FRAME_SLEEP_0: &[&str] = &[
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
];

const FRAME_SLEEP_1: &[&str] = &[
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
];

// ---------------------------------------------------------------------------
// Emotion Symbols
// ---------------------------------------------------------------------------

const SYM_HEART: &[&str] = &[".r.r.", "rrrrr", ".rrr.", "..r.."];

const SYM_STAR: &[&str] = &["..s..", ".sws.", "swwws", ".sws.", "..s.."];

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
    fn all_pet_frames_match_grid_dimensions() {
        let frames = [
            FRAME_IDLE_0,
            FRAME_IDLE_1,
            FRAME_BLINK,
            FRAME_TYPING_0,
            FRAME_TYPING_1,
            FRAME_HAPPY_0,
            FRAME_HAPPY_1,
            FRAME_PET_0,
            FRAME_PET_1,
            FRAME_FEED_0,
            FRAME_FEED_1,
            FRAME_DRAG_0,
            FRAME_DRAG_1,
            FRAME_YAWN,
            FRAME_SLEEP_0,
            FRAME_SLEEP_1,
        ];
        for frame in frames {
            assert_eq!(frame.len(), PET_GRID_H);
            for row in frame {
                assert_eq!(row.len(), PET_GRID_W);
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
    fn idle_transitions_through_yawn_and_sleep_to_zero_fps_dormant() {
        let mut pet = PetState::new(0);
        assert_eq!(pet.tick_mode(true, true), TickMode::Active);

        // Before doze threshold: still Idle
        pet.step_tick(DOZE_AFTER_MS - 1);
        assert_eq!(pet.mood, PetMood::Idle);

        // Crosses doze threshold: Yawn
        pet.step_tick(DOZE_AFTER_MS);
        assert!(matches!(pet.mood, PetMood::Yawn { .. }));
        assert_eq!(pet.tick_mode(true, true), TickMode::Active);

        // Yawn finishes: Sleep (400 ms cadence)
        let sleep_start = DOZE_AFTER_MS + YAWN_MS;
        pet.step_tick(sleep_start);
        assert!(matches!(pet.mood, PetMood::Sleep { .. }));
        assert_eq!(pet.tick_mode(true, true), TickMode::Sleep);

        // Sleep settles into Dormant (0 fps)
        pet.step_tick(sleep_start + DORMANT_AFTER_SLEEP_MS);
        assert_eq!(pet.mood, PetMood::Dormant);
        assert_eq!(pet.tick_mode(true, true), TickMode::Off);

        // Typing wakes Gemini immediately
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
    fn render_runs_merges_adjacent_pixels() {
        let pet = PetState::new(0);
        let runs = pet.render_runs(true);
        assert!(!runs.is_empty());
        assert!(runs.iter().any(|r| r.len > 1));
    }
}
