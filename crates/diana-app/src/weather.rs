//! GPUI view that paints the weather canvas behind the note text (see `diana_core::weather`).
//!
//! The view sits under the note's scroll area, so the text, code boxes and pictures are painted
//! over it. It only draws and never takes the pointer. Its timer runs only while the window is
//! active and something is falling, lying on a block or being blown about; a clear, settled sky
//! costs nothing.

use std::time::{Duration, Instant};

use diana_core::weather::{CAP_MAX, CAP_STEP, Ledge, Precip, Sky, Wind};
use gpui::{
    App, Bounds, ContentMask, Context, Global, Hsla, IntoElement, ParentElement as _, PathBuilder,
    Pixels, Point, Render, Rgba, Styled as _, Task, Window, canvas, div, fill, point, px, size,
};

use crate::editor::EditorPerch;

/// Frame interval while the weather is moving (about 60 fps).
const TICK: Duration = Duration::from_millis(16);

/// Weather settings (persisted in `config.toml`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeatherSettings {
    /// What falls.
    pub precip: Precip,
    /// How windy it is.
    pub wind: Wind,
    /// Whether the weather fades out right behind the text column.
    pub avoid_text: bool,
    /// Whether a storm flashes lightning.
    pub lightning: bool,
}

impl Default for WeatherSettings {
    fn default() -> Self {
        Self {
            precip: Precip::None,
            wind: Wind::None,
            avoid_text: true,
            lightning: true,
        }
    }
}

impl Global for WeatherSettings {}

/// Current weather settings (a clear sky until the user picks something).
pub fn settings(cx: &App) -> WeatherSettings {
    cx.try_global::<WeatherSettings>()
        .copied()
        .unwrap_or_default()
}

/// The weather canvas behind the note.
pub struct WeatherView {
    sky: Sky,
    window_active: bool,
    dark: bool,
    avoid_text: bool,
    bounds: Option<Bounds<Pixels>>,
    perches: Vec<EditorPerch>,
    column: Option<(Pixels, Pixels)>,
    tick_task: Option<Task<()>>,
}

impl WeatherView {
    /// A clear sky.
    pub fn new(_cx: &mut Context<Self>) -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x5eed, |d| d.as_nanos() as u64);
        Self {
            sky: Sky::new(seed),
            window_active: true,
            dark: false,
            avoid_text: true,
            bounds: None,
            perches: Vec::new(),
            column: None,
            tick_task: None,
        }
    }

    /// Whether the view has anything to draw (the workspace skips the editor query when not).
    pub fn is_active(&self) -> bool {
        !self.sky.is_idle()
    }

    /// Pauses the weather while the window is in the background.
    pub fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.window_active == active {
            return;
        }
        self.window_active = active;
        self.ensure_timer(cx);
    }

    /// Takes the settings, the theme and where the block tops and the text column are now.
    pub fn sync(
        &mut self,
        cfg: WeatherSettings,
        dark: bool,
        perches: Vec<EditorPerch>,
        column: Option<(Pixels, Pixels)>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = self.dark != dark || self.avoid_text != cfg.avoid_text;
        self.dark = dark;
        self.avoid_text = cfg.avoid_text;
        if self.sky.precip() != cfg.precip {
            self.sky.set_precip(cfg.precip);
            changed = true;
        }
        if self.sky.wind() != cfg.wind {
            self.sky.set_wind(cfg.wind);
            changed = true;
        }
        self.sky.set_lightning(cfg.lightning);
        self.perches = perches;
        self.column = column;
        self.apply_geometry();
        if changed {
            cx.notify();
        }
        self.ensure_timer(cx);
    }

    /// Hands the sky the block tops and text column in its own coordinates.
    fn apply_geometry(&mut self) {
        let Some(bounds) = self.bounds else {
            return;
        };
        let (ox, oy) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        let ledges = self
            .perches
            .iter()
            .map(|p| Ledge {
                id: p.id,
                left: f32::from(p.left_x) - ox,
                right: f32::from(p.right_x) - ox,
                y: f32::from(p.y) - oy,
            })
            .collect();
        self.sky.set_ledges(ledges);
        self.sky.set_column(
            self.column
                .filter(|_| self.avoid_text)
                .map(|(l, r)| (f32::from(l) - ox, f32::from(r) - ox)),
        );
    }

    fn ensure_timer(&mut self, cx: &mut Context<Self>) {
        let want = self.window_active && !self.sky.is_idle();
        if !want {
            self.tick_task = None;
            return;
        }
        if self.tick_task.is_some() {
            return;
        }
        self.tick_task = Some(cx.spawn(async move |this, cx| {
            let mut last = Instant::now();
            loop {
                cx.background_executor().timer(TICK).await;
                let dt = last.elapsed().as_secs_f32();
                last = Instant::now();
                let keep_going = this
                    .update(cx, |this, cx| {
                        this.sky.step(dt);
                        cx.notify();
                        let keep = this.window_active && !this.sky.is_idle();
                        if !keep {
                            this.tick_task = None;
                        }
                        keep
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }
}

impl Render for WeatherView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let sky = self.sky.clone();
        let dark = self.dark;
        div().absolute().inset_0().child(
            canvas(
                move |bounds, _, cx| {
                    entity.update(cx, |this, _| {
                        let moved = this.bounds != Some(bounds);
                        this.bounds = Some(bounds);
                        this.sky
                            .resize(f32::from(bounds.size.width), f32::from(bounds.size.height));
                        if moved {
                            this.apply_geometry();
                        }
                    });
                },
                move |bounds, _, window, _| {
                    if sky.is_idle() {
                        return;
                    }
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        paint_sky(&sky, bounds, dark, window);
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}

// ------------------------------------------------------------------ painting

type Rgb = (u8, u8, u8);

struct Colors {
    rain: Rgb,
    snow: Rgb,
    cap: Rgba,
    cap_edge: Rgba,
    petal: Rgb,
    flash: Rgb,
    wind: Rgb,
}

const LEAVES: [Rgb; 4] = [
    (214, 120, 60),
    (196, 150, 60),
    (176, 92, 52),
    (222, 172, 82),
];

fn colors(dark: bool) -> Colors {
    if dark {
        Colors {
            rain: (170, 195, 230),
            snow: (235, 240, 248),
            cap: rgba8((240, 244, 250), 0.92),
            cap_edge: rgba8((255, 255, 255), 0.30),
            petal: (245, 175, 195),
            flash: (200, 215, 255),
            wind: (190, 205, 230),
        }
    } else {
        Colors {
            rain: (70, 95, 130),
            snow: (135, 155, 182),
            cap: rgba8((242, 244, 248), 1.0),
            cap_edge: rgba8((135, 155, 182), 0.6),
            petal: (236, 150, 170),
            flash: (120, 140, 190),
            wind: (110, 125, 150),
        }
    }
}

fn rgba8((r, g, b): Rgb, a: f32) -> Rgba {
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: a.clamp(0.0, 1.0),
    }
}

fn hsla(rgb: Rgb, a: f32) -> Hsla {
    rgba8(rgb, a).into()
}

fn paint_sky(sky: &Sky, bounds: Bounds<Pixels>, dark: bool, window: &mut Window) {
    let c = colors(dark);
    let o = bounds.origin;
    let at = |x: f32, y: f32| -> Point<Pixels> { point(o.x + px(x), o.y + px(y)) };
    let dot = |window: &mut Window, x: f32, y: f32, r: f32, color: Hsla| {
        let b = Bounds::new(at(x - r, y - r), size(px(r * 2.0), px(r * 2.0)));
        window.paint_quad(fill(b, color).corner_radii(px(r)));
    };

    // lightning: a soft wash from the top and a thin light along every block top
    let glow = sky.lightning_glow();
    if glow > 0.02 && sky.precip() == Precip::Storm {
        let peak = if dark { 0.16 } else { 0.10 } * glow;
        let height = f32::from(bounds.size.height) * 0.6;
        let bands = 8;
        for i in 0..bands {
            let band = Bounds::new(
                at(0.0, height / bands as f32 * i as f32),
                size(bounds.size.width, px(height / bands as f32 + 1.0)),
            );
            let a = peak * (1.0 - i as f32 / bands as f32);
            window.paint_quad(fill(band, hsla(c.flash, a)));
        }
        for cap in sky.caps.values() {
            let line = Bounds::new(
                at(cap.left + 6.0, cap.y),
                size(px((cap.right - cap.left - 12.0).max(0.0)), px(1.0)),
            );
            window.paint_quad(fill(line, hsla(c.flash, 0.5 * glow)));
        }
    }

    // wind lines
    for s in &sky.streaks {
        let k = s.age / s.max_age;
        let a = (k * std::f32::consts::PI).sin()
            * (0.12 + sky.wind_speed() * 0.025)
            * sky.fade(s.x + s.len / 2.0, 0.15);
        if a < 0.01 {
            continue;
        }
        let mut pb = PathBuilder::stroke(px(1.0));
        pb.move_to(at(s.x, s.y));
        pb.curve_to(
            at(s.x + s.len, s.y + s.curve * 0.3),
            at(s.x + s.len / 2.0, s.y + s.curve),
        );
        if let Ok(path) = pb.build() {
            window.paint_path(path, hsla(c.wind, a));
        }
    }

    match sky.precip() {
        Precip::Rain | Precip::Storm => {
            // three opacity bands, each one path: far cheaper than a path per drop
            let wind = sky.wind_speed();
            let mut bands: [Option<PathBuilder>; 3] = [None, None, None];
            for p in &sky.particles {
                let a = p.alpha * sky.fade(p.x, 0.16);
                let i = ((a / 0.30) * 3.0).clamp(0.0, 2.0) as usize;
                let vx = p.vx + wind * 0.9;
                let pb = bands[i].get_or_insert_with(|| PathBuilder::stroke(px(1.0)));
                pb.move_to(at(p.x, p.y));
                pb.line_to(at(p.x - vx * 1.7, p.y - p.vy * 1.7));
            }
            for (i, pb) in bands.into_iter().enumerate() {
                if let Some(Ok(path)) = pb.map(PathBuilder::build) {
                    let a = [0.12, 0.19, 0.27][i];
                    window.paint_path(path, hsla(c.rain, a));
                }
            }
            for s in &sky.splashes {
                let a = 0.55 * s.life * sky.fade(s.x, 0.6);
                let b = Bounds::new(at(s.x, s.y), size(px(1.4), px(1.4)));
                window.paint_quad(fill(b, hsla(c.rain, a)));
            }
        }
        Precip::Snow => {
            for p in &sky.particles {
                dot(
                    window,
                    p.x,
                    p.y,
                    p.size,
                    hsla(c.snow, p.alpha * sky.fade(p.x, 0.2)),
                );
            }
        }
        Precip::Petal | Precip::Leaf => {
            let leaf = sky.precip() == Precip::Leaf;
            for p in &sky.particles {
                let flip = (sky.time() * 0.04 + p.phase).cos();
                let color = if leaf {
                    LEAVES[usize::from(p.tint) % LEAVES.len()]
                } else {
                    c.petal
                };
                let a = p.alpha * sky.fade(p.x, 0.25);
                paint_leaf(window, o, p.x, p.y, p.size, p.rot, flip, leaf, color, a);
            }
        }
        Precip::None => {}
    }

    // snow caps on the block tops
    for cap in sky.caps.values() {
        if cap.heights.iter().all(|h| *h < 0.05) {
            continue;
        }
        let (l, r) = (cap.left + 4.0, cap.right - 4.0);
        let mut fillp = PathBuilder::fill();
        fillp.move_to(at(l, cap.y));
        let mut edge = PathBuilder::stroke(px(0.7));
        edge.move_to(at(l, cap.y));
        for (i, h) in cap.heights.iter().enumerate() {
            let x = (cap.left + i as f32 * CAP_STEP + CAP_STEP / 2.0).clamp(l, r);
            let top = at(x, cap.y - h.min(CAP_MAX));
            fillp.line_to(top);
            edge.line_to(top);
        }
        fillp.line_to(at(r, cap.y));
        fillp.close();
        if let Ok(path) = fillp.build() {
            window.paint_path(path, Hsla::from(c.cap));
        }
        if let Ok(path) = edge.build() {
            window.paint_path(path, Hsla::from(c.cap_edge));
        }
    }
    for d in &sky.dust {
        let a = 0.6 * d.life * sky.fade(d.x, 0.3);
        let b = Bounds::new(at(d.x, d.y), size(px(1.3), px(1.3)));
        window.paint_quad(fill(b, hsla(c.snow, a)));
    }

    // petals and leaves lying on blocks and carried by the wind
    for r in &sky.resting {
        let color = if r.leaf {
            LEAVES[usize::from(r.tint) % LEAVES.len()]
        } else {
            c.petal
        };
        let a = (r.life / 120.0).min(1.0) * 0.85;
        let flip = if r.leaf { 1.0 } else { 0.45 };
        paint_leaf(window, o, r.x, r.y, r.size, r.rot, flip, r.leaf, color, a);
    }
    for b in &sky.blown {
        let color = if b.leaf {
            LEAVES[usize::from(b.tint) % LEAVES.len()]
        } else {
            c.petal
        };
        let flip = (sky.time() * 0.08 + b.phase).cos();
        let a = b.life * sky.fade(b.x, 0.3);
        paint_leaf(window, o, b.x, b.y, b.size, b.rot, flip, b.leaf, color, a);
    }
}

/// One petal (a squashed teardrop) or leaf (a pointed oval) turned by `rot`. `flip` squashes it
/// to fake the tumble in the air.
#[allow(clippy::too_many_arguments)] // a painting helper: position, shape, tumble and colour
fn paint_leaf(
    window: &mut Window,
    origin: Point<Pixels>,
    x: f32,
    y: f32,
    s: f32,
    rot: f32,
    flip: f32,
    leaf: bool,
    color: Rgb,
    alpha: f32,
) {
    if alpha < 0.02 {
        return;
    }
    let squash = flip.abs().max(0.2);
    let (sin, cos) = rot.sin_cos();
    let at = |px_: f32, py_: f32| -> Point<Pixels> {
        let (lx, ly) = if leaf {
            (px_ * squash, py_)
        } else {
            (px_, py_ * squash)
        };
        point(
            origin.x + px(x + lx * cos - ly * sin),
            origin.y + px(y + lx * sin + ly * cos),
        )
    };
    let mut pb = PathBuilder::fill();
    if leaf {
        pb.move_to(at(0.0, -s * 1.3));
        pb.curve_to(at(0.0, s * 1.2), at(s * 0.95, -s * 0.2));
        pb.curve_to(at(0.0, -s * 1.3), at(-s * 0.95, -s * 0.2));
    } else {
        pb.move_to(at(0.0, -s));
        pb.cubic_bezier_to(at(0.0, s), at(s * 0.9, -s * 0.9), at(s * 0.8, s * 0.5));
        pb.cubic_bezier_to(at(0.0, -s), at(-s * 0.8, s * 0.5), at(-s * 0.9, -s * 0.9));
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, hsla(color, alpha));
    }
}
