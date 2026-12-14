//! UI-free simulation behind the weather canvas that can sit behind the note text.
//!
//! The weather has two independent layers: [`Precip`] (rain, storm, snow, petals, leaves) and
//! [`Wind`] (none, breeze, gusts). [`Sky`] owns the particles and steps them in pixel space; the
//! app only paints what it finds in the public fields. The sky is told where the tops of the
//! document blocks are ([`Ledge`]): rain splashes on them, snow settles into a thin cap that a
//! gust blows away, and petals and leaves rest on them until the wind lifts them off again.
//!
//! Motion constants are written per 60 Hz frame and scaled by the real elapsed time, so the
//! weather looks the same at any refresh rate. Randomness comes from a small seeded generator, so
//! the simulation is deterministic and testable.

use std::collections::HashMap;

/// What falls from the sky.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Precip {
    /// Clear sky.
    #[default]
    None,
    /// Fine, slightly slanted rain.
    Rain,
    /// Heavier rain with an occasional soft flash of lightning.
    Storm,
    /// Slow snow that settles on block tops.
    Snow,
    /// Cherry-blossom petals.
    Petal,
    /// Autumn leaves.
    Leaf,
}

impl Precip {
    /// Every kind, in the order Settings lists them.
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::Rain,
        Self::Storm,
        Self::Snow,
        Self::Petal,
        Self::Leaf,
    ];

    /// Stable identifier stored in `config.toml`.
    pub fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Rain => "rain",
            Self::Storm => "storm",
            Self::Snow => "snow",
            Self::Petal => "petal",
            Self::Leaf => "leaf",
        }
    }

    /// Reads an identifier written by [`Precip::id`].
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    /// Particles per square pixel and the most there ever are.
    fn density(self) -> (f32, usize) {
        match self {
            Self::None => (0.0, 0),
            Self::Rain => (2.2e-4, 240),
            Self::Storm => (4.2e-4, 400),
            Self::Snow => (2.2e-4, 220),
            Self::Petal => (7.0e-5, 70),
            Self::Leaf => (5.0e-5, 50),
        }
    }
}

/// How windy it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wind {
    /// Still air.
    #[default]
    None,
    /// A steady light breeze.
    Breeze,
    /// Mostly calm, with a strong gust every few seconds.
    Gust,
}

impl Wind {
    /// Every kind, in the order Settings lists them.
    pub const ALL: [Self; 3] = [Self::None, Self::Breeze, Self::Gust];

    /// Stable identifier stored in `config.toml`.
    pub fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Breeze => "breeze",
            Self::Gust => "gust",
        }
    }

    /// Reads an identifier written by [`Wind::id`].
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|w| w.id() == id)
    }
}

/// A horizontal block top the weather can react to, in the sky's own pixel coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ledge {
    /// Stable id of the block, so snow stays with its block while the note scrolls.
    pub id: u64,
    /// Left end.
    pub left: f32,
    /// Right end.
    pub right: f32,
    /// Vertical position of the top edge.
    pub y: f32,
}

/// One falling piece: a raindrop, snowflake, petal or leaf (fields are used per kind).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    /// Horizontal position.
    pub x: f32,
    /// Vertical position.
    pub y: f32,
    /// Own horizontal speed per frame (before wind).
    pub vx: f32,
    /// Fall speed per frame.
    pub vy: f32,
    /// Size: radius of a flake, half-length of a petal or leaf.
    pub size: f32,
    /// Rotation in radians (petals and leaves).
    pub rot: f32,
    /// Spin per frame (petals and leaves).
    pub spin: f32,
    /// Phase of the sway and tumble.
    pub phase: f32,
    /// Base opacity, `0..=1`.
    pub alpha: f32,
    /// Index into the leaf colour list.
    pub tint: u8,
}

/// A droplet thrown up by rain hitting a block top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Splash {
    /// Position.
    pub x: f32,
    /// Position.
    pub y: f32,
    /// Horizontal speed per frame.
    pub vx: f32,
    /// Vertical speed per frame.
    pub vy: f32,
    /// Remaining life, `1.0` down to `0.0`.
    pub life: f32,
}

/// Snow resting on top of one block, as a height per 3 px column.
#[derive(Clone, Debug, PartialEq)]
pub struct Cap {
    /// Left end of the block top.
    pub left: f32,
    /// Right end of the block top.
    pub right: f32,
    /// Vertical position of the block top.
    pub y: f32,
    /// Snow height in px for every [`CAP_STEP`] wide column, at most [`CAP_MAX`].
    pub heights: Vec<f32>,
}

/// Width of one column of snow on a [`Cap`].
pub const CAP_STEP: f32 = 3.0;
/// The most snow that piles up on a block top.
pub const CAP_MAX: f32 = 5.0;

/// A petal or leaf lying on a block top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resting {
    /// Whether it is a leaf (otherwise a petal).
    pub leaf: bool,
    /// Index into the leaf colour list.
    pub tint: u8,
    /// Position.
    pub x: f32,
    /// Position.
    pub y: f32,
    /// Size.
    pub size: f32,
    /// Rotation in radians.
    pub rot: f32,
    /// Frames left before it fades away.
    pub life: f32,
}

/// A petal or leaf the wind has picked up again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blown {
    /// Whether it is a leaf (otherwise a petal).
    pub leaf: bool,
    /// Index into the leaf colour list.
    pub tint: u8,
    /// Position.
    pub x: f32,
    /// Position.
    pub y: f32,
    /// Horizontal speed per frame.
    pub vx: f32,
    /// Vertical speed per frame.
    pub vy: f32,
    /// Size.
    pub size: f32,
    /// Rotation in radians.
    pub rot: f32,
    /// Spin per frame.
    pub spin: f32,
    /// Phase of the tumble.
    pub phase: f32,
    /// Remaining opacity.
    pub life: f32,
}

/// A grain of snow blown off a block top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dust {
    /// Position.
    pub x: f32,
    /// Position.
    pub y: f32,
    /// Horizontal speed per frame.
    pub vx: f32,
    /// Vertical speed per frame.
    pub vy: f32,
    /// Remaining life, `1.0` down to `0.0`.
    pub life: f32,
}

/// A faint curved line that shows a gust of wind passing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Streak {
    /// Start position.
    pub x: f32,
    /// Start position.
    pub y: f32,
    /// Length.
    pub len: f32,
    /// How far the line bows.
    pub curve: f32,
    /// Frames lived.
    pub age: f32,
    /// Frames it lives in all.
    pub max_age: f32,
}

/// Small xorshift generator: weather needs no quality, only speed and repeatability.
#[derive(Clone, Debug)]
struct Rng(u64);

impl Rng {
    fn next_f32(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        ((x >> 40) as f32) / ((1u64 << 24) as f32)
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }

    fn chance(&mut self, p: f32) -> bool {
        self.next_f32() < p
    }
}

/// Wind speed (px per frame) above which snow, petals and leaves stop settling and what rests is
/// blown away.
const STRONG_WIND: f32 = 2.6;
/// Number of leaf colours the app knows.
pub const LEAF_TINTS: u8 = 4;
/// Most petals and leaves lying around at once.
const MAX_RESTING: usize = 60;
/// Most carried-off petals and leaves at once.
const MAX_BLOWN: usize = 40;
/// Longest step simulated in one go, in 60 Hz frames (a stalled window must not jump).
const MAX_FRAMES: f32 = 4.0;

/// The whole weather: settings, particles and everything that settled.
#[derive(Clone, Debug)]
pub struct Sky {
    precip: Precip,
    wind: Wind,
    lightning: bool,
    width: f32,
    height: f32,
    column: Option<(f32, f32)>,
    ledges: Vec<Ledge>,
    rng: Rng,
    clock: f32,
    wind_now: f32,
    gust_left: f32,
    next_gust: f32,
    flash: f32,
    next_flash: f32,
    /// Falling raindrops, snowflakes, petals or leaves.
    pub particles: Vec<Particle>,
    /// Droplets thrown up by rain.
    pub splashes: Vec<Splash>,
    /// Snow lying on block tops, by block id.
    pub caps: HashMap<u64, Cap>,
    /// Petals and leaves lying on block tops.
    pub resting: Vec<Resting>,
    /// Petals and leaves carried off by the wind.
    pub blown: Vec<Blown>,
    /// Snow blown off block tops.
    pub dust: Vec<Dust>,
    /// Faint lines that show the wind.
    pub streaks: Vec<Streak>,
}

impl Sky {
    /// An empty, clear sky. `seed` makes the weather repeatable.
    pub fn new(seed: u64) -> Self {
        Self {
            precip: Precip::None,
            wind: Wind::None,
            lightning: true,
            width: 0.0,
            height: 0.0,
            column: None,
            ledges: Vec::new(),
            rng: Rng(seed | 1),
            clock: 0.0,
            wind_now: 0.0,
            gust_left: 0.0,
            next_gust: 200.0,
            flash: 0.0,
            next_flash: 240.0,
            particles: Vec::new(),
            splashes: Vec::new(),
            caps: HashMap::new(),
            resting: Vec::new(),
            blown: Vec::new(),
            dust: Vec::new(),
            streaks: Vec::new(),
        }
    }

    /// The current precipitation.
    pub fn precip(&self) -> Precip {
        self.precip
    }

    /// The current wind setting.
    pub fn wind(&self) -> Wind {
        self.wind
    }

    /// Current wind speed in px per frame (eases toward the setting).
    pub fn wind_speed(&self) -> f32 {
        self.wind_now
    }

    /// Simulated time in 60 Hz frames, for tumble and sway phases when painting.
    pub fn time(&self) -> f32 {
        self.clock
    }

    /// Changes what falls; what already settled fades or blows away by itself.
    pub fn set_precip(&mut self, precip: Precip) {
        if self.precip == precip {
            return;
        }
        self.precip = precip;
        self.particles.clear();
        self.refill(true);
    }

    /// Changes the wind.
    pub fn set_wind(&mut self, wind: Wind) {
        self.wind = wind;
        if wind != Wind::Gust {
            self.gust_left = 0.0;
        }
    }

    /// Switches the flash of lightning in a storm.
    pub fn set_lightning(&mut self, on: bool) {
        self.lightning = on;
    }

    /// Sets the size of the canvas; the number of particles follows its area.
    pub fn resize(&mut self, width: f32, height: f32) {
        let (w, h) = (width.max(0.0), height.max(0.0));
        if (w - self.width).abs() < 0.5 && (h - self.height).abs() < 0.5 {
            return;
        }
        self.width = w;
        self.height = h;
        self.refill(false);
    }

    /// Where the text is: weather behind this stretch of x fades out so it never fights the
    /// words. `None` lets it show everywhere.
    pub fn set_column(&mut self, column: Option<(f32, f32)>) {
        self.column = column;
    }

    /// How visible weather is at `x`, from `min` right behind the text to `1.0` beside it.
    pub fn fade(&self, x: f32, min: f32) -> f32 {
        let Some((left, right)) = self.column else {
            return 1.0;
        };
        let d = (left - x).max(x - right);
        let k = ((d + 12.0) / 50.0).clamp(0.0, 1.0);
        min + (1.0 - min) * k
    }

    /// Tells the sky where the block tops are now. Snow stays with its block (a block whose width
    /// changed starts clean); blocks that are gone lose their snow.
    pub fn set_ledges(&mut self, ledges: Vec<Ledge>) {
        let mut keep = HashMap::with_capacity(ledges.len());
        for l in &ledges {
            let columns = (((l.right - l.left) / CAP_STEP).ceil() as usize).max(1);
            let mut cap = self.caps.remove(&l.id).unwrap_or(Cap {
                left: l.left,
                right: l.right,
                y: l.y,
                heights: Vec::new(),
            });
            if cap.heights.len() != columns {
                cap.heights = vec![0.0; columns];
            }
            cap.left = l.left;
            cap.right = l.right;
            cap.y = l.y;
            keep.insert(l.id, cap);
        }
        self.caps = keep;
        self.ledges = ledges;
    }

    /// Brightness of the lightning wash right now, `0.0..=1.0`: a quick double flicker.
    pub fn lightning_glow(&self) -> f32 {
        let f = self.flash;
        if f > 0.55 {
            f
        } else if f > 0.35 {
            f * 0.3
        } else {
            f
        }
    }

    /// Whether nothing is moving or lying around: the app can stop its timer.
    pub fn is_idle(&self) -> bool {
        self.precip == Precip::None
            && self.wind == Wind::None
            && self.wind_now < 0.05
            && self.flash < 0.02
            && self.particles.is_empty()
            && self.splashes.is_empty()
            && self.resting.is_empty()
            && self.blown.is_empty()
            && self.dust.is_empty()
            && self.streaks.is_empty()
            && self
                .caps
                .values()
                .all(|c| c.heights.iter().all(|h| *h < 0.05))
    }

    /// Advances the weather by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        if self.width <= 0.0 || self.height <= 0.0 {
            return;
        }
        let f = (dt * 60.0).clamp(0.0, MAX_FRAMES);
        if f <= 0.0 {
            return;
        }
        self.clock += f;
        self.step_wind(f);
        self.step_lightning(f);
        self.step_particles(f);
        self.step_settled(f);
        self.step_loose(f);
    }

    // ---------------------------------------------------------------- wind

    fn step_wind(&mut self, f: f32) {
        let target = match self.wind {
            Wind::None => 0.0,
            Wind::Breeze => 1.3 + 0.4 * (self.clock * 0.01).sin(),
            Wind::Gust => {
                if self.gust_left > 0.0 {
                    self.gust_left -= f;
                    5.5
                } else {
                    self.next_gust -= f;
                    if self.next_gust <= 0.0 {
                        self.gust_left = self.rng.range(100.0, 150.0);
                        self.next_gust = self.rng.range(220.0, 440.0);
                    }
                    0.4
                }
            }
        };
        self.wind_now += (target - self.wind_now) * (0.03 * f).min(1.0);
        if self.wind == Wind::None && self.wind_now.abs() < 0.05 {
            self.wind_now = 0.0;
        }

        if self.wind_now > 1.1 && self.rng.chance(self.wind_now * 0.018 * f) {
            self.streaks.push(Streak {
                x: self.rng.range(-60.0, self.width * 0.7),
                y: self.rng.range(20.0, self.height),
                len: self.rng.range(50.0, 140.0),
                curve: self.rng.range(-7.0, 7.0),
                age: 0.0,
                max_age: self.rng.range(45.0, 75.0),
            });
        }
        let speed = self.wind_now;
        for s in &mut self.streaks {
            s.age += f;
            s.x += speed * 1.6 * f;
        }
        self.streaks.retain(|s| s.age < s.max_age);

        // a strong gust over a bare sky still carries a stray leaf through
        if self.wind_now > 3.0
            && matches!(self.precip, Precip::None | Precip::Rain)
            && self.blown.len() < MAX_BLOWN / 4
            && self.rng.chance(0.025 * f)
        {
            let b = Blown {
                leaf: true,
                tint: self.leaf_tint(),
                x: -10.0,
                y: self.rng.range(40.0, (self.height - 40.0).max(41.0)),
                vx: self.rng.range(3.0, 5.0),
                vy: self.rng.range(-0.5, 0.5),
                size: self.rng.range(3.0, 5.0),
                rot: self.rng.range(0.0, 6.3),
                spin: 0.15,
                phase: self.rng.range(0.0, 6.3),
                life: 0.7,
            };
            self.blown.push(b);
        }
    }

    fn step_lightning(&mut self, f: f32) {
        if self.precip == Precip::Storm && self.lightning {
            self.next_flash -= f;
            if self.next_flash <= 0.0 {
                self.flash = 1.0;
                self.next_flash = self.rng.range(360.0, 780.0);
            }
        }
        self.flash *= 0.955f32.powf(f);
        if self.flash < 0.005 {
            self.flash = 0.0;
        }
    }

    // ----------------------------------------------------------- particles

    fn target_count(&self) -> usize {
        let (density, max) = self.precip.density();
        if max == 0 {
            return 0;
        }
        ((self.width * self.height * density) as usize).clamp(12, max)
    }

    /// Brings the particle count in line with the area; `init` scatters new ones over the sky,
    /// otherwise they start above it.
    fn refill(&mut self, init: bool) {
        let want = self.target_count();
        self.particles.truncate(want);
        while self.particles.len() < want {
            let p = self.make_particle(init);
            self.particles.push(p);
        }
    }

    fn leaf_tint(&mut self) -> u8 {
        (self.rng.next_f32() * f32::from(LEAF_TINTS)) as u8 % LEAF_TINTS
    }

    fn make_particle(&mut self, init: bool) -> Particle {
        let (w, h) = (self.width, self.height);
        let y = if init {
            self.rng.range(0.0, h)
        } else {
            -self.rng.range(0.0, 60.0)
        };
        let shift = self.wind_now * 30.0;
        let mut p = Particle {
            x: 0.0,
            y,
            vx: 0.0,
            vy: 0.0,
            size: 1.0,
            rot: 0.0,
            spin: 0.0,
            phase: self.rng.range(0.0, 6.3),
            alpha: 1.0,
            tint: 0,
        };
        match self.precip {
            Precip::None => {}
            Precip::Rain => {
                p.x = self.rng.range(-80.0, w + 80.0) - shift;
                p.vx = self.rng.range(-1.5, -1.1);
                p.vy = self.rng.range(7.0, 10.0);
                p.alpha = self.rng.range(0.12, 0.26);
            }
            Precip::Storm => {
                p.x = self.rng.range(-80.0, w + 120.0) - shift;
                p.vx = self.rng.range(-3.4, -2.2);
                p.vy = self.rng.range(10.0, 14.0);
                p.alpha = self.rng.range(0.14, 0.30);
            }
            Precip::Snow => {
                p.x = self.rng.range(-50.0, w + 50.0) - shift;
                p.vy = self.rng.range(0.35, 0.95);
                p.size = self.rng.range(0.9, 2.4);
                p.alpha = self.rng.range(0.45, 0.85);
            }
            Precip::Petal => {
                p.x = self.rng.range(-20.0, w + 60.0) - shift;
                p.vx = self.rng.range(0.25, 0.6);
                p.vy = self.rng.range(0.45, 0.9);
                p.size = self.rng.range(3.0, 5.2);
                p.rot = self.rng.range(0.0, 6.3);
                p.spin = self.rng.range(-0.025, 0.025);
                p.alpha = self.rng.range(0.55, 0.9);
            }
            Precip::Leaf => {
                p.x = self.rng.range(-20.0, w + 60.0) - shift;
                p.vx = self.rng.range(0.15, 0.45);
                p.vy = self.rng.range(0.6, 1.1);
                p.size = self.rng.range(4.0, 6.5);
                p.rot = self.rng.range(0.0, 6.3);
                p.spin = self.rng.range(-0.03, 0.03);
                p.alpha = self.rng.range(0.6, 0.9);
                p.tint = self.leaf_tint();
            }
        }
        p
    }

    /// The ledge a thing moving from `prev_y` to `y` at `x` lands on, if any.
    fn ledge_hit(&self, x: f32, prev_y: f32, y: f32, inset: f32) -> Option<Ledge> {
        self.ledges
            .iter()
            .find(|l| prev_y < l.y && y >= l.y && x >= l.left + inset && x <= l.right - inset)
            .copied()
    }

    fn step_particles(&mut self, f: f32) {
        let wind = self.wind_now;
        let precip = self.precip;
        let clock = self.clock;
        let (w, h) = (self.width, self.height);
        let mut parts = std::mem::take(&mut self.particles);
        for slot in &mut parts {
            let p = *slot;
            let prev_y = p.y;
            let mut np = p;
            let mut respawn = false;
            match precip {
                Precip::None => respawn = true,
                Precip::Rain | Precip::Storm => {
                    np.x += (p.vx + wind * 0.9) * f;
                    np.y += p.vy * f;
                    if let Some(l) = self.ledge_hit(np.x, prev_y, np.y, 0.0) {
                        let n = if precip == Precip::Storm { 4 } else { 3 };
                        self.splash(np.x, l.y, n);
                        respawn = true;
                    } else if np.y > h {
                        if self.rng.chance(0.35) {
                            self.splash(np.x, h - 1.0, 2);
                        }
                        respawn = true;
                    } else if np.x > w + 40.0 {
                        respawn = true;
                    }
                }
                Precip::Snow => {
                    np.y += p.vy * (1.0 - (wind * 0.05).min(0.35)) * f;
                    np.x += ((clock * 0.012 + p.phase).sin() * 0.45 - 0.1 + wind * 0.75) * f;
                    if wind < STRONG_WIND
                        && let Some(l) = self.ledge_hit(np.x, prev_y, np.y, 0.0)
                    {
                        self.settle_snow(l.id, np.x);
                        respawn = true;
                    } else if np.y > h || np.x > w + 20.0 {
                        respawn = true;
                    }
                }
                Precip::Petal | Precip::Leaf => {
                    np.y += (p.vy + (clock * 0.02 + p.phase).sin() * 0.25) * f;
                    np.x += (p.vx + wind * 0.9 + (clock * 0.011 + p.phase).sin() * 0.6) * f;
                    np.rot += (p.spin + wind * 0.008) * f;
                    let leaf = precip == Precip::Leaf;
                    if wind < STRONG_WIND
                        && let Some(l) = self.ledge_hit(np.x, prev_y, np.y, 6.0)
                        && self.rng.chance(0.6)
                    {
                        let rot = if leaf {
                            1.45 + self.rng.range(-0.25, 0.25)
                        } else {
                            self.rng.range(-0.3, 0.3)
                        };
                        self.resting.push(Resting {
                            leaf,
                            tint: p.tint,
                            x: np.x,
                            y: l.y - if leaf { 2.0 } else { 1.0 },
                            size: p.size,
                            rot,
                            life: self.rng.range(600.0, 1100.0),
                        });
                        respawn = true;
                    } else if np.y > h + 10.0 || np.x > w + 20.0 {
                        respawn = true;
                    }
                }
            }
            if respawn {
                if precip == Precip::None {
                    slot.alpha = -1.0; // dropped below
                } else {
                    *slot = self.make_particle(false);
                }
            } else {
                *slot = np;
            }
        }
        parts.retain(|p| p.alpha >= 0.0);
        self.particles = parts;
    }

    fn splash(&mut self, x: f32, y: f32, n: usize) {
        let wind = self.wind_now;
        for _ in 0..n {
            let s = Splash {
                x,
                y,
                vx: self.rng.range(-1.1, 1.1) + wind * 0.3,
                vy: -self.rng.range(0.8, 2.2),
                life: 1.0,
            };
            self.splashes.push(s);
        }
        if self.splashes.len() > 400 {
            let extra = self.splashes.len() - 400;
            self.splashes.drain(..extra);
        }
    }

    fn settle_snow(&mut self, id: u64, x: f32) {
        let Some(cap) = self.caps.get_mut(&id) else {
            return;
        };
        let b = ((x - cap.left) / CAP_STEP).floor();
        if b < 0.0 {
            return;
        }
        let b = b as usize;
        if b >= cap.heights.len() {
            return;
        }
        cap.heights[b] = (cap.heights[b] + 0.9).min(CAP_MAX);
        for (o, add) in [(-2i32, 0.15f32), (-1, 0.4), (1, 0.4), (2, 0.15)] {
            let j = b as i32 + o;
            if j >= 0
                && let Some(h) = cap.heights.get_mut(j as usize)
            {
                *h = (*h + add).min(CAP_MAX);
            }
        }
    }

    // ------------------------------------------------------ settled things

    fn step_settled(&mut self, f: f32) {
        let wind = self.wind_now;
        let melt = if self.precip == Precip::Snow {
            0.99985f32
        } else {
            0.985
        }
        .powf(f);
        let blow = wind > STRONG_WIND;
        let mut new_dust = Vec::new();
        for cap in self.caps.values_mut() {
            for (i, h) in cap.heights.iter_mut().enumerate() {
                *h *= melt;
                if blow && *h > 0.4 && self.rng.chance(0.035 * f) {
                    *h -= 0.35;
                    new_dust.push(Dust {
                        x: cap.left + i as f32 * CAP_STEP,
                        y: cap.y - *h,
                        vx: wind * self.rng.range(0.5, 1.5),
                        vy: -self.rng.range(0.3, 1.0),
                        life: 1.0,
                    });
                }
            }
        }
        self.dust.extend(new_dust);

        let precip = self.precip;
        let mut lifted = Vec::new();
        let mut keep = Vec::with_capacity(self.resting.len());
        for mut r in std::mem::take(&mut self.resting) {
            let fresh = (precip == Precip::Leaf && r.leaf) || (precip == Precip::Petal && !r.leaf);
            r.life -= if fresh { f } else { f * 4.0 };
            if blow && self.rng.chance(0.02 * wind / 5.0 * f) {
                lifted.push(Blown {
                    leaf: r.leaf,
                    tint: r.tint,
                    x: r.x,
                    y: r.y,
                    vx: wind * 0.6,
                    vy: -self.rng.range(1.0, 2.2),
                    size: r.size,
                    rot: r.rot,
                    spin: 0.12,
                    phase: self.rng.range(0.0, 6.3),
                    life: 0.8,
                });
            } else if r.life > 0.0 {
                keep.push(r);
            }
        }
        if keep.len() > MAX_RESTING {
            let extra = keep.len() - MAX_RESTING;
            keep.drain(..extra);
        }
        self.resting = keep;
        self.blown.extend(lifted);
    }

    fn step_loose(&mut self, f: f32) {
        let wind = self.wind_now;
        let clock = self.clock;
        let (w, h) = (self.width, self.height);
        for (i, b) in self.blown.iter_mut().enumerate() {
            b.x += b.vx * (0.4 + wind / 5.0) * f;
            b.y += (b.vy + (clock * 0.05 + i as f32).sin() * 0.4) * f;
            b.vy = b.vy * 0.97 + 0.03;
            b.rot += b.spin * f;
            b.life -= 0.004 * f;
        }
        self.blown
            .retain(|b| b.x <= w + 20.0 && b.y <= h + 20.0 && b.life > 0.0);
        if self.blown.len() > MAX_BLOWN {
            let extra = self.blown.len() - MAX_BLOWN;
            self.blown.drain(..extra);
        }

        for d in &mut self.dust {
            d.x += d.vx * f;
            d.y += d.vy * f;
            d.vy += 0.012 * f;
            d.life -= 0.012 * f;
        }
        self.dust.retain(|d| d.life > 0.0 && d.x <= w + 10.0);

        for s in &mut self.splashes {
            s.x += s.vx * f;
            s.y += s.vy * f;
            s.vy += 0.13 * f;
            s.life -= 0.05 * f;
        }
        self.splashes.retain(|s| s.life > 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sky(precip: Precip, wind: Wind) -> Sky {
        let mut s = Sky::new(7);
        s.resize(700.0, 400.0);
        s.set_precip(precip);
        s.set_wind(wind);
        s
    }

    fn run(s: &mut Sky, seconds: f32) {
        for _ in 0..(seconds * 60.0) as usize {
            s.step(1.0 / 60.0);
        }
    }

    fn ledge() -> Ledge {
        Ledge {
            id: 1,
            left: 100.0,
            right: 500.0,
            y: 200.0,
        }
    }

    #[test]
    fn ids_round_trip() {
        for p in Precip::ALL {
            assert_eq!(Precip::from_id(p.id()), Some(p));
        }
        for w in Wind::ALL {
            assert_eq!(Wind::from_id(w.id()), Some(w));
        }
        assert_eq!(Precip::from_id("hail"), None);
        assert_eq!(Wind::from_id(""), None);
    }

    #[test]
    fn particle_count_follows_area_and_kind() {
        let mut s = sky(Precip::Rain, Wind::None);
        let small = s.particles.len();
        assert!(small >= 12);
        s.resize(1600.0, 1000.0);
        assert!(s.particles.len() > small);
        assert!(s.particles.len() <= 240);
        s.set_precip(Precip::None);
        assert!(s.particles.is_empty());
    }

    #[test]
    fn clear_sky_is_idle_and_does_nothing() {
        let mut s = sky(Precip::None, Wind::None);
        assert!(s.is_idle());
        run(&mut s, 1.0);
        assert!(s.is_idle());
    }

    #[test]
    fn rain_splashes_on_a_ledge() {
        let mut s = sky(Precip::Rain, Wind::None);
        s.set_ledges(vec![ledge()]);
        let mut seen = false;
        for _ in 0..240 {
            s.step(1.0 / 60.0);
            if s.splashes.iter().any(|d| (d.y - 200.0).abs() < 40.0) {
                seen = true;
                break;
            }
        }
        assert!(seen);
    }

    #[test]
    fn snow_piles_up_and_melts_when_it_stops() {
        let mut s = sky(Precip::Snow, Wind::None);
        s.set_ledges(vec![ledge()]);
        run(&mut s, 20.0);
        let piled: f32 = s.caps[&1].heights.iter().sum();
        assert!(piled > 5.0, "piled {piled}");
        assert!(s.caps[&1].heights.iter().all(|h| *h <= CAP_MAX));

        s.set_precip(Precip::None);
        run(&mut s, 20.0);
        assert!(s.is_idle(), "everything melted away");
    }

    #[test]
    fn snow_stays_with_its_block_when_it_moves_and_goes_when_removed() {
        let mut s = sky(Precip::Snow, Wind::None);
        s.set_ledges(vec![ledge()]);
        run(&mut s, 15.0);
        let before: f32 = s.caps[&1].heights.iter().sum();
        let mut moved = ledge();
        moved.y = 150.0;
        s.set_ledges(vec![moved]);
        let after: f32 = s.caps[&1].heights.iter().sum();
        assert!((before - after).abs() < f32::EPSILON);
        assert_eq!(s.caps[&1].y, 150.0);
        s.set_ledges(Vec::new());
        assert!(s.caps.is_empty());
    }

    #[test]
    fn a_gust_blows_snow_and_petals_off_their_blocks() {
        let mut s = sky(Precip::Snow, Wind::None);
        s.set_ledges(vec![ledge()]);
        run(&mut s, 20.0);
        let before: f32 = s.caps[&1].heights.iter().sum();
        assert!(before > 5.0);
        s.set_wind(Wind::Gust);
        // keep it snowing and wait through the first gust
        let mut dusted = false;
        for _ in 0..(60 * 20) {
            s.step(1.0 / 60.0);
            if !s.dust.is_empty() {
                dusted = true;
                break;
            }
        }
        assert!(dusted, "a gust should lift snow dust");

        let mut p = sky(Precip::Petal, Wind::None);
        p.set_ledges(vec![ledge()]);
        run(&mut p, 12.0);
        assert!(!p.resting.is_empty(), "petals should land");
        p.set_wind(Wind::Gust);
        let mut carried = false;
        for _ in 0..(60 * 20) {
            p.step(1.0 / 60.0);
            if !p.blown.is_empty() {
                carried = true;
                break;
            }
        }
        assert!(carried, "a gust should carry petals off");
    }

    #[test]
    fn gusts_come_and_go_and_a_breeze_is_steady() {
        let mut g = sky(Precip::None, Wind::Gust);
        let (mut max, mut min_after) = (0.0f32, f32::MAX);
        for i in 0..(60 * 40) {
            g.step(1.0 / 60.0);
            max = max.max(g.wind_speed());
            if i > 60 * 20 {
                min_after = min_after.min(g.wind_speed());
            }
        }
        assert!(max > 3.0, "max {max}");
        assert!(min_after < 1.5, "calm between gusts, {min_after}");

        let mut b = sky(Precip::None, Wind::Breeze);
        run(&mut b, 10.0);
        let v = b.wind_speed();
        assert!((0.8..=1.8).contains(&v), "breeze {v}");

        b.set_wind(Wind::None);
        run(&mut b, 10.0);
        assert!(b.wind_speed() < 0.05);
    }

    #[test]
    fn only_a_storm_flashes_and_it_can_be_switched_off() {
        let mut s = sky(Precip::Storm, Wind::None);
        let mut flashed = false;
        for _ in 0..(60 * 15) {
            s.step(1.0 / 60.0);
            flashed |= s.lightning_glow() > 0.5;
        }
        assert!(flashed);

        let mut quiet = sky(Precip::Storm, Wind::None);
        quiet.set_lightning(false);
        for _ in 0..(60 * 15) {
            quiet.step(1.0 / 60.0);
            assert_eq!(quiet.lightning_glow(), 0.0);
        }

        let mut rain = sky(Precip::Rain, Wind::None);
        for _ in 0..(60 * 15) {
            rain.step(1.0 / 60.0);
            assert_eq!(rain.lightning_glow(), 0.0);
        }
    }

    #[test]
    fn weather_fades_behind_the_text_column() {
        let mut s = sky(Precip::Rain, Wind::None);
        assert_eq!(s.fade(300.0, 0.16), 1.0);
        s.set_column(Some((200.0, 500.0)));
        let inside = s.fade(350.0, 0.16);
        let outside = s.fade(50.0, 0.16);
        assert!((inside - 0.16).abs() < 1e-6);
        assert!((outside - 1.0).abs() < 1e-6);
        let edge = s.fade(190.0, 0.16);
        assert!(edge > inside && edge < outside);
    }

    #[test]
    fn simulation_is_deterministic_and_survives_odd_steps() {
        let run_once = || {
            let mut s = sky(Precip::Leaf, Wind::Gust);
            s.set_ledges(vec![ledge()]);
            run(&mut s, 10.0);
            (s.particles.len(), s.resting.len(), s.blown.len())
        };
        assert_eq!(run_once(), run_once());

        let mut s = sky(Precip::Rain, Wind::Breeze);
        s.step(0.0);
        s.step(30.0); // a stalled window must not explode the simulation
        assert!(
            s.particles
                .iter()
                .all(|p| p.x.is_finite() && p.y.is_finite())
        );
        s.resize(0.0, 0.0);
        s.step(0.016);
    }
}
