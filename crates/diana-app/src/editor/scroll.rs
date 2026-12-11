//! Smooth caret-follow scrolling and typewriter-mode target calculation.
//!
//! Pure `gpui` geometry and timing logic (no UI component library dependency), driven frame-by-frame
//! by [`super::element::EditorElement`] alongside [`super::EditorAnim`].

use std::time::Instant;

use gpui::{Global, Pixels, px};

/// How clicking an outline heading scrolls the note to its target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutlineScrollStyle {
    /// Glide smoothly over nearby headings; for jumps farther than 2.5 viewports, pre-jump
    /// near the target and glide the final stretch so long notes stay fast and responsive.
    #[default]
    Smart,
    /// Glide smoothly across the entire distance regardless of note length.
    Full,
    /// Jump straight to the heading without a scroll animation.
    Instant,
}

impl OutlineScrollStyle {
    pub const ALL: [Self; 3] = [Self::Smart, Self::Full, Self::Instant];

    pub fn id(self) -> &'static str {
        match self {
            Self::Smart => "smart",
            Self::Full => "full",
            Self::Instant => "instant",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "smart" => Some(Self::Smart),
            "full" => Some(Self::Full),
            "instant" => Some(Self::Instant),
            _ => None,
        }
    }
}

/// Global preference for outline heading jump scrolling.
#[derive(Clone, Copy, Default)]
pub struct OutlineScroll(pub OutlineScrollStyle);

impl Global for OutlineScroll {}

/// Exponential damping rate for caret-follow scrolling (1/s). Slightly slower than smooth caret
/// (`34.0`) so the cursor settles first and the viewport glides beneath it (~120–160 ms).
const SCROLL_RESPONSE: f32 = 18.0;

/// Exponential damping rate for outline heading jumps (1/s), giving a slightly more relaxed glide
/// (~200–250 ms).
const JUMP_SCROLL_RESPONSE: f32 = 14.0;

/// Top breathing margin when aligning a jumped heading to the top of the viewport.
const JUMP_TOP_MARGIN: Pixels = px(24.0);

/// In [`OutlineScrollStyle::Smart`], jumps farther than this multiple of viewport height pre-jump
/// to [`SMART_GLIDE_DISTANCE`] viewports away before gliding into place.
const SMART_TELEPORT_THRESHOLD: f32 = 2.5;

/// Remaining distance (in viewport heights) to glide after a smart pre-jump.
const SMART_GLIDE_DISTANCE: f32 = 1.2;

/// Brief paint-only highlight pulse on the target heading after an outline jump.
#[derive(Clone, Copy, Debug)]
pub(crate) struct JumpFlash {
    pub line: usize,
    started: Instant,
}

impl JumpFlash {
    const FADE_IN_SECS: f32 = 0.10;
    const HOLD_SECS: f32 = 0.12;
    const FADE_OUT_SECS: f32 = 0.42;

    pub(crate) fn new(line: usize, now: Instant) -> Self {
        Self { line, started: now }
    }

    /// Returns the highlight intensity in `0.0..=1.0`, or `None` once the pulse has finished.
    pub(crate) fn alpha(&self, now: Instant) -> Option<f32> {
        let t = now.saturating_duration_since(self.started).as_secs_f32();
        let total = Self::FADE_IN_SECS + Self::HOLD_SECS + Self::FADE_OUT_SECS;
        if t >= total {
            return None;
        }
        if t < Self::FADE_IN_SECS {
            Some((t / Self::FADE_IN_SECS).clamp(0.0, 1.0))
        } else if t < Self::FADE_IN_SECS + Self::HOLD_SECS {
            Some(1.0)
        } else {
            let p =
                ((t - Self::FADE_IN_SECS - Self::HOLD_SECS) / Self::FADE_OUT_SECS).clamp(0.0, 1.0);
            // Smooth cubic ease-out fade
            let inv = 1.0 - p;
            Some(inv * inv * inv)
        }
    }
}

/// Brief paint-only highlight pulse over the affected byte range after an undo or redo.
#[derive(Clone, Debug)]
pub(crate) struct EditFlash {
    pub range: std::ops::Range<usize>,
    started: Instant,
}

impl EditFlash {
    const FADE_IN_SECS: f32 = 0.06;
    const HOLD_SECS: f32 = 0.08;
    const FADE_OUT_SECS: f32 = 0.30;

    pub(crate) fn new(range: std::ops::Range<usize>, now: Instant) -> Self {
        Self {
            range,
            started: now,
        }
    }

    /// Returns the highlight intensity in `0.0..=1.0`, or `None` once the pulse has finished.
    pub(crate) fn alpha(&self, now: Instant) -> Option<f32> {
        let t = now.saturating_duration_since(self.started).as_secs_f32();
        let total = Self::FADE_IN_SECS + Self::HOLD_SECS + Self::FADE_OUT_SECS;
        if t >= total {
            return None;
        }
        if t < Self::FADE_IN_SECS {
            Some((t / Self::FADE_IN_SECS).clamp(0.0, 1.0))
        } else if t < Self::FADE_IN_SECS + Self::HOLD_SECS {
            Some(1.0)
        } else {
            let p =
                ((t - Self::FADE_IN_SECS - Self::HOLD_SECS) / Self::FADE_OUT_SECS).clamp(0.0, 1.0);
            let inv = 1.0 - p;
            Some(inv * inv * inv)
        }
    }
}

/// Stop animating and snap to target once within this distance.
const SETTLE_EPSILON: Pixels = px(0.5);

/// External scroll delta threshold above which we assume the user took over scrolling (e.g.
/// touchpad gesture or scrollbar drag) and immediately yield.
const EXTERNAL_SCROLL_THRESHOLD: Pixels = px(1.0);

/// Vertical anchor ratio in typewriter mode (0.45 = slightly above viewport center).
const TYPEWRITER_ANCHOR: f32 = 0.45;

/// Distances larger than this multiple of viewport height snap directly rather than gliding across
/// thousands of pixels (avoids shaping every intermediate line on Ctrl+End / long jumps).
const SNAP_VIEWPORT_MULTIPLIER: f32 = 1.5;

/// Extra frames to wait when the desired scroll is currently clamped by `max_scroll_y`, giving the
/// outer scroll container a frame to update its content height after inserting a line at EOF.
const CLAMP_RETRY_FRAMES: u8 = 2;

/// Input geometry for one frame of caret-follow scroll computation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScrollFrame {
    pub view_top: Pixels,
    pub view_bottom: Pixels,
    pub caret_top: Pixels,
    pub caret_height: Pixels,
    pub current_y: Pixels,
    pub max_scroll_y: Pixels,
    pub typewriter: bool,
}

/// Outcome of advancing [`CaretScroll`] by one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollStep {
    /// New `scroll.offset().y` to apply, if it changed.
    pub next_y: Option<Pixels>,
    /// Whether another animation frame should be requested.
    pub needs_frame: bool,
}

/// Target calculation result distinguishing "in band" from "wanted to move, clamped by bounds".
#[derive(Clone, Copy, Debug, PartialEq)]
struct TargetResult {
    clamped: Pixels,
    was_clamped: bool,
}

/// Active target strategy for [`CaretScroll`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ScrollGoal {
    /// Keep the caret inside the comfort band (or centered in typewriter mode).
    #[default]
    FollowCaret,
    /// Smoothly bring the jumped heading to the top margin (or centered in typewriter mode).
    Jump { style: OutlineScrollStyle },
}

/// Computes the target `scroll.offset().y` for the given viewport and caret geometry.
///
/// Returns `None` when the caret is already within the comfortable band (or centered in typewriter
/// mode) and does not need to move.
fn compute_target(goal: ScrollGoal, frame: ScrollFrame) -> Option<TargetResult> {
    let view_height = frame.view_bottom - frame.view_top;
    if view_height <= px(1.0) {
        return None;
    }
    let min_y = -frame.max_scroll_y.max(Pixels::ZERO);

    let raw = if frame.typewriter {
        let anchor = frame.view_top + view_height * TYPEWRITER_ANCHOR;
        let caret_mid = frame.caret_top + frame.caret_height * 0.5;
        frame.current_y + (anchor - caret_mid)
    } else {
        match goal {
            ScrollGoal::Jump { .. } => {
                frame.current_y + (frame.view_top + JUMP_TOP_MARGIN - frame.caret_top)
            }
            ScrollGoal::FollowCaret => {
                let (top_margin, bottom_margin) = comfort_margins(view_height, frame.caret_height);
                let caret_bottom = frame.caret_top + frame.caret_height;
                if frame.caret_top < frame.view_top + top_margin {
                    frame.current_y + (frame.view_top + top_margin - frame.caret_top)
                } else if caret_bottom > frame.view_bottom - bottom_margin {
                    frame.current_y - (caret_bottom - (frame.view_bottom - bottom_margin))
                } else {
                    return None;
                }
            }
        }
    };

    let clamped = raw.min(Pixels::ZERO).max(min_y);
    let was_clamped = (raw - clamped).abs() > SETTLE_EPSILON;
    Some(TargetResult {
        clamped,
        was_clamped,
    })
}

/// Dynamic top and bottom comfort margins scaled by line height and clamped to the viewport so a
/// short window never oscillates between top and bottom constraints.
pub(crate) fn comfort_margins(view_height: Pixels, caret_height: Pixels) -> (Pixels, Pixels) {
    let mut top = (caret_height * 1.5).max(px(36.0)).min(view_height * 0.16);
    let mut bottom = (caret_height * 3.0).max(px(64.0)).min(view_height * 0.28);
    if top + bottom + caret_height > view_height {
        let avail = (view_height - caret_height).max(Pixels::ZERO);
        let sum = f32::from(top + bottom);
        if sum > 0.0 {
            let scale = f32::from(avail) / sum;
            top *= scale;
            bottom *= scale;
        } else {
            top = Pixels::ZERO;
            bottom = Pixels::ZERO;
        }
    }
    (top, bottom)
}

/// Smooth viewport scroll controller for caret tracking and outline jumps.
#[derive(Default)]
pub(crate) struct CaretScroll {
    active: bool,
    goal: ScrollGoal,
    retry_frames: u8,
    last_applied_y: Option<Pixels>,
    last_step: Option<Instant>,
}

impl CaretScroll {
    /// Whether a caret-follow or outline jump scroll animation is currently in progress.
    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    /// Starts a smooth jump to the caret's current line (used when clicking an outline heading).
    pub(crate) fn start_jump(&mut self, style: OutlineScrollStyle) {
        self.active = true;
        self.goal = ScrollGoal::Jump { style };
        self.retry_frames = CLAMP_RETRY_FRAMES;
        self.last_applied_y = None;
        self.last_step = None;
    }

    /// Cancels any ongoing caret-follow scroll (e.g. when the user scrolls manually or switches
    /// notes).
    pub(crate) fn cancel(&mut self) {
        self.active = false;
        self.goal = ScrollGoal::FollowCaret;
        self.retry_frames = 0;
        self.last_applied_y = None;
        self.last_step = None;
    }

    /// Advances the scroll controller for the current paint frame.
    ///
    /// Pass `trigger = true` when the caret moved or text changed (`editor.reveal_caret`).
    pub(crate) fn advance(
        &mut self,
        trigger: bool,
        frame: ScrollFrame,
        now: Instant,
    ) -> ScrollStep {
        if trigger {
            self.active = true;
            self.goal = ScrollGoal::FollowCaret;
            self.retry_frames = CLAMP_RETRY_FRAMES;
        } else if !self.active {
            return ScrollStep {
                next_y: None,
                needs_frame: false,
            };
        } else if let Some(last_y) = self.last_applied_y
            && (frame.current_y - last_y).abs() > EXTERNAL_SCROLL_THRESHOLD
        {
            // Something outside this controller moved the scroll container (touchpad, scrollbar
            // drag, etc.): yield immediately so we never fight the user.
            self.cancel();
            return ScrollStep {
                next_y: None,
                needs_frame: false,
            };
        }

        let dt = self.last_step.map_or(1.0 / 60.0, |last| {
            now.duration_since(last).as_secs_f32().clamp(0.001, 0.05)
        });
        self.advance_with_dt(frame, dt, now)
    }

    fn advance_with_dt(&mut self, frame: ScrollFrame, dt: f32, now: Instant) -> ScrollStep {
        let Some(target) = compute_target(self.goal, frame) else {
            self.cancel();
            return ScrollStep {
                next_y: None,
                needs_frame: false,
            };
        };

        let diff = target.clamped - frame.current_y;
        if diff.abs() <= SETTLE_EPSILON {
            if target.was_clamped && self.retry_frames > 0 {
                // At the end of a note, `max_scroll_y` may lag by one layout frame after a newline
                // increases content height. Keep watching briefly before giving up.
                self.retry_frames -= 1;
                self.last_applied_y = Some(frame.current_y);
                self.last_step = Some(now);
                return ScrollStep {
                    next_y: None,
                    needs_frame: true,
                };
            }
            self.cancel();
            return ScrollStep {
                next_y: None,
                needs_frame: false,
            };
        }

        let view_height = frame.view_bottom - frame.view_top;
        let min_y = -frame.max_scroll_y.max(Pixels::ZERO);

        let response = match self.goal {
            ScrollGoal::FollowCaret => {
                if diff.abs() > view_height * SNAP_VIEWPORT_MULTIPLIER {
                    self.cancel();
                    return ScrollStep {
                        next_y: Some(target.clamped),
                        needs_frame: false,
                    };
                }
                SCROLL_RESPONSE
            }
            ScrollGoal::Jump {
                style: OutlineScrollStyle::Instant,
            } => {
                self.cancel();
                return ScrollStep {
                    next_y: Some(target.clamped),
                    needs_frame: false,
                };
            }
            ScrollGoal::Jump {
                style: OutlineScrollStyle::Smart,
            } => {
                if diff.abs() > view_height * SMART_TELEPORT_THRESHOLD {
                    // Pre-jump to ~1.2 viewports before the heading so we skip shaping thousands
                    // of intermediate lines, then glide the final stretch smoothly.
                    let sign = f32::from(diff).signum();
                    let pre = (target.clamped - view_height * (SMART_GLIDE_DISTANCE * sign))
                        .min(Pixels::ZERO)
                        .max(min_y);
                    self.retry_frames = 0;
                    self.last_applied_y = Some(pre);
                    self.last_step = Some(now);
                    return ScrollStep {
                        next_y: Some(pre),
                        needs_frame: true,
                    };
                }
                JUMP_SCROLL_RESPONSE
            }
            ScrollGoal::Jump {
                style: OutlineScrollStyle::Full,
            } => JUMP_SCROLL_RESPONSE,
        };

        let factor = 1.0 - (-response * dt).exp();
        let next = frame.current_y + diff * factor;
        if (target.clamped - next).abs() <= SETTLE_EPSILON {
            self.cancel();
            ScrollStep {
                next_y: Some(target.clamped),
                needs_frame: false,
            }
        } else {
            self.retry_frames = 0;
            self.last_applied_y = Some(next);
            self.last_step = Some(now);
            ScrollStep {
                next_y: Some(next),
                needs_frame: true,
            }
        }
    }
}

/// Default text-dim veil opacity for typewriter focus dimming.
pub const FOCUS_DIM_OPACITY_DEFAULT: f32 = 0.35;
pub const FOCUS_DIM_OPACITY_MIN: f32 = 0.15;
pub const FOCUS_DIM_OPACITY_MAX: f32 = 0.60;
pub const FOCUS_DIM_OPACITY_STEP: f32 = 0.05;

/// Default subtle background tint shade opacity for typewriter focus dimming.
pub const FOCUS_SHADE_OPACITY_DEFAULT: f32 = 0.06;
pub const FOCUS_SHADE_OPACITY_MIN: f32 = 0.0;
pub const FOCUS_SHADE_OPACITY_MAX: f32 = 0.14;
pub const FOCUS_SHADE_OPACITY_STEP: f32 = 0.02;

pub fn clamp_focus_dim_opacity(v: f32) -> f32 {
    if !v.is_finite() {
        return FOCUS_DIM_OPACITY_DEFAULT;
    }
    ((v / FOCUS_DIM_OPACITY_STEP).round() * FOCUS_DIM_OPACITY_STEP)
        .clamp(FOCUS_DIM_OPACITY_MIN, FOCUS_DIM_OPACITY_MAX)
}

pub fn clamp_focus_shade_opacity(v: f32) -> f32 {
    if !v.is_finite() {
        return FOCUS_SHADE_OPACITY_DEFAULT;
    }
    ((v / FOCUS_SHADE_OPACITY_STEP).round() * FOCUS_SHADE_OPACITY_STEP)
        .clamp(FOCUS_SHADE_OPACITY_MIN, FOCUS_SHADE_OPACITY_MAX)
}

/// Configuration for the typewriter spotlight veil over unfocused blocks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypewriterDim {
    /// Whether unfocused blocks are dimmed while [`super::TypewriterMode`] is active.
    pub enabled: bool,
    /// Page-background veil opacity that dims unfocused text (`0.15..=0.60`).
    pub dim_opacity: f32,
    /// Subtle surface shade contrast over unfocused zones (`0.0..=0.14`).
    pub shade_opacity: f32,
    /// Whether to draw crisp 1 px divider lines along the spotlight boundaries.
    pub divider: bool,
}

impl Default for TypewriterDim {
    fn default() -> Self {
        Self {
            enabled: true,
            dim_opacity: FOCUS_DIM_OPACITY_DEFAULT,
            shade_opacity: FOCUS_SHADE_OPACITY_DEFAULT,
            divider: true,
        }
    }
}

impl Global for TypewriterDim {}

/// Exponential damping rate for the focus spotlight band edges (1/s).
const FOCUS_BAND_RESPONSE: f32 = 22.0;

/// Exponential damping rate when fading the focus veil in (1/s).
const FOCUS_ALPHA_IN_RESPONSE: f32 = 10.0;

/// Exponential damping rate when fading the focus veil out for browsing (1/s).
const FOCUS_ALPHA_OUT_RESPONSE: f32 = 16.0;

/// Distances larger than this snap the focus band instead of sliding across the whole note.
const FOCUS_BAND_SNAP_DISTANCE: Pixels = px(600.0);

/// Paint-only spotlight dim state for typewriter mode: smoothly tracks the focused block band
/// and gently fades out while the user browses with manual scrolling.
#[derive(Default)]
pub(crate) struct FocusDim {
    /// Smoothed focus band `(top, bottom)` in editor-local coordinates.
    band: Option<(Pixels, Pixels)>,
    /// Current veil intensity in `0.0..=1.0`.
    alpha: f32,
    /// Temporarily yielded because the user scrolled manually; cleared on the next edit/move.
    yielded: bool,
}

impl FocusDim {
    /// Temporarily fades out the focus veil while the user browses the note manually.
    pub(crate) fn yield_to_browse(&mut self) {
        self.yielded = true;
    }

    /// Re-enables the focus veil when the user resumes typing, moving the caret, or jumping.
    pub(crate) fn wake(&mut self) {
        self.yielded = false;
    }

    /// Whether the veil is currently yielded for manual browsing.
    #[cfg(test)]
    pub(crate) fn is_yielded(&self) -> bool {
        self.yielded
    }

    /// Resets all animation state (e.g. when opening another note).
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Advances the spotlight band and fade alpha by `dt` seconds.
    ///
    /// Returns `(Some((top, bottom, alpha)), needs_frame)` when the veil should be painted.
    pub(crate) fn step(
        &mut self,
        enabled: bool,
        target_band: Option<(Pixels, Pixels)>,
        dt: f32,
    ) -> (Option<(Pixels, Pixels, f32)>, bool) {
        let want_on = enabled && !self.yielded && target_band.is_some();
        let target_alpha = if want_on { 1.0 } else { 0.0 };

        let alpha_diff = target_alpha - self.alpha;
        let alpha_moving = if alpha_diff.abs() <= 0.005 {
            self.alpha = target_alpha;
            false
        } else {
            let rate = if target_alpha > self.alpha {
                FOCUS_ALPHA_IN_RESPONSE
            } else {
                FOCUS_ALPHA_OUT_RESPONSE
            };
            self.alpha += alpha_diff * (1.0 - (-rate * dt).exp());
            if (target_alpha - self.alpha).abs() <= 0.005 {
                self.alpha = target_alpha;
                false
            } else {
                true
            }
        };

        let mut band_moving = false;
        if let Some((t_top, t_bot)) = target_band {
            match self.band {
                Some((c_top, c_bot))
                    if self.alpha > 0.01
                        && (t_top - c_top).abs() <= FOCUS_BAND_SNAP_DISTANCE
                        && (t_bot - c_bot).abs() <= FOCUS_BAND_SNAP_DISTANCE =>
                {
                    let d_top = t_top - c_top;
                    let d_bot = t_bot - c_bot;
                    if d_top.abs() <= SETTLE_EPSILON && d_bot.abs() <= SETTLE_EPSILON {
                        self.band = Some((t_top, t_bot));
                    } else {
                        let f = 1.0 - (-FOCUS_BAND_RESPONSE * dt).exp();
                        let n_top = c_top + d_top * f;
                        let n_bot = c_bot + d_bot * f;
                        if (t_top - n_top).abs() <= SETTLE_EPSILON
                            && (t_bot - n_bot).abs() <= SETTLE_EPSILON
                        {
                            self.band = Some((t_top, t_bot));
                        } else {
                            self.band = Some((n_top, n_bot));
                            band_moving = true;
                        }
                    }
                }
                _ => {
                    self.band = Some((t_top, t_bot));
                }
            }
        } else if self.alpha <= 0.005 {
            self.band = None;
        }

        let draw = (self.alpha > 0.005)
            .then_some(self.band)
            .flatten()
            .map(|(top, bottom)| (top, bottom, self.alpha));
        (draw, alpha_moving || (band_moving && self.alpha > 0.005))
    }
}

/// Bottom overscroll padding for the note scroll container, giving room to write comfortably near
/// the end of a note (and to center the last line in typewriter mode).
pub fn bottom_overscroll(viewport_height: Pixels, typewriter: bool) -> Pixels {
    let vh = f32::from(viewport_height).max(0.0);
    if typewriter {
        px((vh * 0.55).max(160.0))
    } else {
        px((vh * 0.40).max(120.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn base_frame() -> ScrollFrame {
        ScrollFrame {
            view_top: px(0.0),
            view_bottom: px(600.0),
            caret_top: px(300.0),
            caret_height: px(28.0),
            current_y: px(-100.0),
            max_scroll_y: px(1000.0),
            typewriter: false,
        }
    }

    #[test]
    fn caret_inside_comfort_band_does_not_scroll() {
        let mut ctrl = CaretScroll::default();
        let step = ctrl.advance(true, base_frame(), Instant::now());
        assert_eq!(step.next_y, None);
        assert!(!step.needs_frame);
        assert!(!ctrl.is_active());
    }

    #[test]
    fn newline_near_bottom_glides_smoothly_to_comfort_margin() {
        let mut ctrl = CaretScroll::default();
        let mut now = Instant::now();
        let mut y = px(-100.0);
        // Caret at 560..588 in a 0..600 view -> well inside bottom comfort zone (~84px)
        let doc_caret_y = px(560.0) - y;
        let expected_bottom_margin = comfort_margins(px(600.0), px(28.0)).1;
        let expected_y = y - (px(560.0) + px(28.0) - (px(600.0) - expected_bottom_margin));

        let mut steps = 0;
        let mut first_step = None;
        loop {
            let frame = ScrollFrame {
                caret_top: doc_caret_y + y,
                current_y: y,
                ..base_frame()
            };
            let step = ctrl.advance(steps == 0, frame, now);
            if let Some(next) = step.next_y {
                if first_step.is_none() {
                    first_step = Some(next);
                }
                assert!(next < y, "should move downward (more negative offset)");
                y = next;
            }
            steps += 1;
            if !step.needs_frame || steps > 60 {
                break;
            }
            now += Duration::from_millis(16);
        }

        // Did not snap in a single frame
        assert!(steps > 3, "expected smooth multi-frame glide, got {steps}");
        assert!(
            (first_step.unwrap() - expected_y).abs() > px(10.0),
            "first frame should move part-way, not snap"
        );
        assert!(
            (y - expected_y).abs() <= SETTLE_EPSILON,
            "should converge to target: y={y:?}, expected={expected_y:?}"
        );
        assert!(!ctrl.is_active());
    }

    #[test]
    fn rapid_newlines_chase_updated_target_without_stalling() {
        let mut ctrl = CaretScroll::default();
        let mut now = Instant::now();
        let mut y = px(-100.0);
        let mut doc_caret_y = px(660.0); // initially 560 in view

        // Press Enter 5 times on consecutive frames
        for _ in 0..5 {
            doc_caret_y += px(28.0);
            let frame = ScrollFrame {
                caret_top: doc_caret_y + y,
                current_y: y,
                ..base_frame()
            };
            let step = ctrl.advance(true, frame, now);
            if let Some(next) = step.next_y {
                assert!(next < y);
                y = next;
            }
            assert!(step.needs_frame);
            now += Duration::from_millis(16);
        }

        // Let it settle after releasing Enter
        for _ in 0..60 {
            let frame = ScrollFrame {
                caret_top: doc_caret_y + y,
                current_y: y,
                ..base_frame()
            };
            let step = ctrl.advance(false, frame, now);
            if let Some(next) = step.next_y {
                y = next;
            }
            if !step.needs_frame {
                break;
            }
            now += Duration::from_millis(16);
        }

        let bottom_margin = comfort_margins(px(600.0), px(28.0)).1;
        let final_caret_bottom = doc_caret_y + y + px(28.0);
        assert!(
            (final_caret_bottom - (px(600.0) - bottom_margin)).abs() <= px(1.0),
            "caret should settle at bottom comfort margin, got {final_caret_bottom:?}"
        );
    }

    #[test]
    fn external_scroll_cancels_animation_immediately() {
        let mut ctrl = CaretScroll::default();
        let now = Instant::now();
        let frame = ScrollFrame {
            caret_top: px(560.0),
            ..base_frame()
        };
        let step1 = ctrl.advance(true, frame, now);
        assert!(step1.needs_frame);
        let applied = step1.next_y.unwrap();

        // Simulate user wheel / touchpad moving scroll offset away from what we applied
        let step2 = ctrl.advance(
            false,
            ScrollFrame {
                current_y: applied + px(40.0),
                caret_top: px(560.0) + px(40.0),
                ..base_frame()
            },
            now + Duration::from_millis(16),
        );
        assert_eq!(step2.next_y, None);
        assert!(!step2.needs_frame);
        assert!(!ctrl.is_active());
    }

    #[test]
    fn eof_clamp_retries_until_max_scroll_grows() {
        let mut ctrl = CaretScroll::default();
        let now = Instant::now();
        // Currently at EOF (current_y == -max_scroll_y), caret below comfort zone
        let frame1 = ScrollFrame {
            caret_top: px(560.0),
            current_y: px(-100.0),
            max_scroll_y: px(100.0),
            ..base_frame()
        };
        let step1 = ctrl.advance(true, frame1, now);
        assert_eq!(step1.next_y, None);
        assert!(
            step1.needs_frame,
            "should wait a frame for max_scroll_y to update"
        );

        // Next frame: outer scroll container updated max_scroll_y
        let frame2 = ScrollFrame {
            max_scroll_y: px(200.0),
            ..frame1
        };
        let step2 = ctrl.advance(false, frame2, now + Duration::from_millis(16));
        assert!(
            step2.next_y.is_some_and(|y| y < px(-100.0)),
            "should start gliding once max_scroll_y grows"
        );
        assert!(step2.needs_frame);
    }

    #[test]
    fn large_jump_snaps_instead_of_gliding() {
        let mut ctrl = CaretScroll::default();
        let frame = ScrollFrame {
            caret_top: px(2500.0),
            current_y: px(0.0),
            max_scroll_y: px(5000.0),
            ..base_frame()
        };
        let step = ctrl.advance(true, frame, Instant::now());
        assert!(step.next_y.is_some());
        assert!(!step.needs_frame, "large jump should snap directly");
        assert!(!ctrl.is_active());
    }

    #[test]
    fn typewriter_mode_centers_caret_at_anchor() {
        let mut ctrl = CaretScroll::default();
        let mut now = Instant::now();
        let mut y = px(-200.0);
        let doc_caret_y = px(400.0) - y; // caret_top = 400 in 0..600 view

        for i in 0..60 {
            let frame = ScrollFrame {
                caret_top: doc_caret_y + y,
                current_y: y,
                typewriter: true,
                ..base_frame()
            };
            let step = ctrl.advance(i == 0, frame, now);
            if let Some(next) = step.next_y {
                y = next;
            }
            if !step.needs_frame {
                break;
            }
            now += Duration::from_millis(16);
        }

        let caret_mid = doc_caret_y + y + px(14.0);
        let expected_anchor = px(600.0 * TYPEWRITER_ANCHOR);
        assert!(
            (caret_mid - expected_anchor).abs() <= px(1.0),
            "typewriter should settle caret center at 45% anchor, got {caret_mid:?} vs {expected_anchor:?}"
        );
    }

    #[test]
    fn short_viewport_never_has_overlapping_margins() {
        let (top, bottom) = comfort_margins(px(60.0), px(28.0));
        assert!(top + bottom + px(28.0) <= px(60.01));
    }

    #[test]
    fn smart_jump_prejumps_far_targets_then_glides_into_top_margin() {
        let mut ctrl = CaretScroll::default();
        ctrl.start_jump(OutlineScrollStyle::Smart);
        let mut now = Instant::now();
        let mut y = px(0.0);
        // Heading at doc y = 4000 (> 2.5 * 600 viewports away)
        let doc_caret_y = px(4000.0);

        // First step should pre-jump close to the target (~1.2 viewports = 720px away)
        let step1 = ctrl.advance(
            false,
            ScrollFrame {
                caret_top: doc_caret_y + y,
                current_y: y,
                max_scroll_y: px(6000.0),
                ..base_frame()
            },
            now,
        );
        let pre_y = step1.next_y.expect("should pre-jump on first step");
        assert!(step1.needs_frame, "should continue gliding after pre-jump");
        let target_y = -(doc_caret_y - JUMP_TOP_MARGIN);
        assert!(
            ((target_y - pre_y).abs() - px(600.0 * SMART_GLIDE_DISTANCE)).abs() < px(2.0),
            "pre-jump should land ~1.2 viewports before target: pre_y={pre_y:?}, target_y={target_y:?}"
        );
        y = pre_y;

        // Remaining frames glide smoothly into the 24px top margin
        let mut glide_steps = 0;
        for _ in 0..80 {
            now += Duration::from_millis(16);
            let step = ctrl.advance(
                false,
                ScrollFrame {
                    caret_top: doc_caret_y + y,
                    current_y: y,
                    max_scroll_y: px(6000.0),
                    ..base_frame()
                },
                now,
            );
            if let Some(next) = step.next_y {
                y = next;
                glide_steps += 1;
            }
            if !step.needs_frame {
                break;
            }
        }
        assert!(glide_steps > 5, "should glide smoothly after pre-jump");
        assert!(
            ((doc_caret_y + y) - JUMP_TOP_MARGIN).abs() <= px(1.0),
            "heading should land at top breathing margin: got {:?}",
            doc_caret_y + y
        );
    }

    #[test]
    fn full_jump_glides_entire_distance_without_prejump() {
        let mut ctrl = CaretScroll::default();
        ctrl.start_jump(OutlineScrollStyle::Full);
        let now = Instant::now();
        let step1 = ctrl.advance(
            false,
            ScrollFrame {
                caret_top: px(4000.0),
                current_y: px(0.0),
                max_scroll_y: px(6000.0),
                ..base_frame()
            },
            now,
        );
        let first_y = step1.next_y.unwrap();
        assert!(step1.needs_frame);
        // Full mode uses exponential damping on the first step rather than pre-jumping ~3200px
        assert!(
            first_y > px(-1500.0),
            "full mode should glide from start without pre-jumping: first_y={first_y:?}"
        );
    }

    #[test]
    fn outline_jump_in_typewriter_mode_centers_heading() {
        let mut ctrl = CaretScroll::default();
        ctrl.start_jump(OutlineScrollStyle::Smart);
        let mut now = Instant::now();
        let mut y = px(0.0);
        let doc_caret_y = px(900.0);

        for _ in 0..80 {
            let step = ctrl.advance(
                false,
                ScrollFrame {
                    caret_top: doc_caret_y + y,
                    current_y: y,
                    max_scroll_y: px(3000.0),
                    typewriter: true,
                    ..base_frame()
                },
                now,
            );
            if let Some(next) = step.next_y {
                y = next;
            }
            if !step.needs_frame {
                break;
            }
            now += Duration::from_millis(16);
        }

        let heading_mid = doc_caret_y + y + px(14.0);
        let expected_anchor = px(600.0 * TYPEWRITER_ANCHOR);
        assert!(
            (heading_mid - expected_anchor).abs() <= px(1.0),
            "typewriter outline jump should center heading: got {heading_mid:?} vs {expected_anchor:?}"
        );
    }

    #[test]
    fn jump_flash_fades_in_holds_and_fades_out() {
        let start = Instant::now();
        let flash = JumpFlash::new(5, start);
        assert_eq!(flash.alpha(start), Some(0.0));
        let mid_in = flash.alpha(start + Duration::from_millis(50)).unwrap();
        assert!(mid_in > 0.3 && mid_in < 0.7);
        assert_eq!(flash.alpha(start + Duration::from_millis(150)), Some(1.0));
        let mid_out = flash.alpha(start + Duration::from_millis(400)).unwrap();
        assert!(mid_out > 0.0 && mid_out < 1.0);
        assert_eq!(flash.alpha(start + Duration::from_millis(700)), None);
    }

    #[test]
    fn outline_scroll_style_ids_round_trip() {
        for style in OutlineScrollStyle::ALL {
            assert_eq!(OutlineScrollStyle::from_id(style.id()), Some(style));
        }
        assert_eq!(OutlineScrollStyle::from_id("unknown"), None);
    }

    #[test]
    fn focus_dim_fades_in_glides_between_blocks_and_yields_on_browse() {
        let mut dim = FocusDim::default();
        // Fade in on first block
        let mut alpha = 0.0;
        for _ in 0..80 {
            let (draw, moving) = dim.step(true, Some((px(100.0), px(160.0))), 0.016);
            if let Some((top, bot, a)) = draw {
                assert_eq!((top, bot), (px(100.0), px(160.0)));
                alpha = a;
            }
            if !moving {
                break;
            }
        }
        assert!((alpha - 1.0).abs() < 0.01, "should converge to full alpha");

        // Move to adjacent block: spotlight band glides smoothly rather than snapping
        let (mid, moving) = dim.step(true, Some((px(180.0), px(240.0))), 0.016);
        let (mid_top, mid_bot, _) = mid.unwrap();
        assert!(moving);
        assert!(mid_top > px(100.0) && mid_top < px(180.0));
        assert!(mid_bot > px(160.0) && mid_bot < px(240.0));

        // Manual scroll yields and fades the veil out smoothly
        dim.yield_to_browse();
        assert!(dim.is_yielded());
        let mut faded = false;
        for _ in 0..80 {
            let (draw, moving) = dim.step(true, Some((px(180.0), px(240.0))), 0.016);
            if draw.is_none() && !moving {
                faded = true;
                break;
            }
        }
        assert!(faded, "focus veil should fade out completely while yielded");

        // Resuming editing wakes the veil back up
        dim.wake();
        assert!(!dim.is_yielded());
        let (woke, moving) = dim.step(true, Some((px(180.0), px(240.0))), 0.016);
        assert!(moving);
        assert!(woke.is_some_and(|(_, _, a)| a > 0.0));
    }

    #[test]
    fn focus_dim_clamping_snaps_to_steps_and_bounds() {
        assert_eq!(clamp_focus_dim_opacity(0.0), FOCUS_DIM_OPACITY_MIN);
        assert_eq!(clamp_focus_dim_opacity(1.0), FOCUS_DIM_OPACITY_MAX);
        assert_eq!(clamp_focus_dim_opacity(f32::NAN), FOCUS_DIM_OPACITY_DEFAULT);
        assert_eq!(clamp_focus_shade_opacity(-0.5), FOCUS_SHADE_OPACITY_MIN);
        assert_eq!(clamp_focus_shade_opacity(0.5), FOCUS_SHADE_OPACITY_MAX);
        assert_eq!(
            clamp_focus_shade_opacity(f32::INFINITY),
            FOCUS_SHADE_OPACITY_DEFAULT
        );
    }
}
