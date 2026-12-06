//! Smooth caret-follow scrolling and typewriter-mode target calculation.
//!
//! Pure `gpui` geometry and timing logic (no UI component library dependency), driven frame-by-frame
//! by [`super::element::EditorElement`] alongside [`super::EditorAnim`].

use std::time::Instant;

use gpui::{Pixels, px};

/// Exponential damping rate for caret-follow scrolling (1/s). Slightly slower than smooth caret
/// (`34.0`) so the cursor settles first and the viewport glides beneath it (~120–160 ms).
const SCROLL_RESPONSE: f32 = 18.0;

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

/// Computes the target `scroll.offset().y` for the given viewport and caret geometry.
///
/// Returns `None` when the caret is already within the comfortable band (or centered in typewriter
/// mode) and does not need to move.
fn compute_target(frame: ScrollFrame) -> Option<TargetResult> {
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
        let (top_margin, bottom_margin) = comfort_margins(view_height, frame.caret_height);
        let caret_bottom = frame.caret_top + frame.caret_height;
        if frame.caret_top < frame.view_top + top_margin {
            frame.current_y + (frame.view_top + top_margin - frame.caret_top)
        } else if caret_bottom > frame.view_bottom - bottom_margin {
            frame.current_y - (caret_bottom - (frame.view_bottom - bottom_margin))
        } else {
            return None;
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

/// Smooth viewport scroll controller for caret tracking.
#[derive(Default)]
pub(crate) struct CaretScroll {
    active: bool,
    retry_frames: u8,
    last_applied_y: Option<Pixels>,
    last_step: Option<Instant>,
}

impl CaretScroll {
    /// Whether a caret-follow scroll animation is currently in progress.
    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    /// Cancels any ongoing caret-follow scroll (e.g. when the user scrolls manually or switches
    /// notes).
    pub(crate) fn cancel(&mut self) {
        self.active = false;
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
        let Some(target) = compute_target(frame) else {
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
        if diff.abs() > view_height * SNAP_VIEWPORT_MULTIPLIER {
            self.cancel();
            return ScrollStep {
                next_y: Some(target.clamped),
                needs_frame: false,
            };
        }

        let factor = 1.0 - (-SCROLL_RESPONSE * dt).exp();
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
}
