use super::*;

/// Whether the caret blinks. The app sets it (see [`init`] for the default, on).
#[derive(Clone, Copy)]
pub struct CaretBlink(pub bool);

impl Global for CaretBlink {}

/// Whether the caret glides smoothly between nearby positions. The app sets it (see [`init`] for
/// the default, on).
#[derive(Clone, Copy)]
pub struct SmoothCaret(pub bool);

impl Global for SmoothCaret {}

/// How long the caret stays solid after moving or typing before starting to breathe.
const BLINK_HOLD_INITIAL: u128 = 420;
/// Duration of one fade-out or fade-in edge in the breathing cycle (ms).
const BLINK_FADE_MS: u128 = 180;
/// Duration of the dark pause in the breathing cycle (ms).
const BLINK_OFF_MS: u128 = 340;
/// Duration of the bright pause in the breathing cycle (ms).
const BLINK_ON_MS: u128 = 380;
/// Full breathing cycle duration (ms).
const BLINK_CYCLE_MS: u128 = BLINK_FADE_MS + BLINK_OFF_MS + BLINK_FADE_MS + BLINK_ON_MS;

/// Paint-only micro-interaction state for an [`Editor`]. Never triggers text re-shaping.
#[derive(Default)]
pub(crate) struct EditorAnim {
    pub(crate) last_frame: Option<Instant>,
    pub(crate) frame_scheduled: bool,
    /// Visual caret rectangle in editor-local coordinates (relative to editor `bounds.origin`).
    pub(crate) caret_visual: Option<gpui::Bounds<Pixels>>,
    /// Block drag handle fade: `(block_index, hovered, alpha)`.
    pub(crate) handle: Option<(usize, bool, f32)>,
    /// Selected block paper-lift transition: `(block_index, linear progress 0..=1)`.
    pub(crate) block_lift: Option<(usize, f32)>,
    /// Active task-checkbox toggle animations: `(zero_based_line, progress 0..=1, target_checked)`.
    pub(crate) checkboxes: Vec<(usize, f32, bool)>,
    /// Active entrance animation for a newly created block in Live mode.
    pub(crate) block_spawn: Option<block_anim::BlockSpawn>,
    /// Active fold/unfold transition for a Callout card in Live mode.
    pub(crate) callout_fold: Option<block_anim::CalloutFoldAnim>,
    /// Active exit animation for a deleted block in Live mode.
    pub(crate) block_delete: Option<block_anim::BlockDelete>,
    /// Smooth expansion of a callout card while dragging a block inside it:
    /// `(callout_start_byte, shift_from_line, linear progress 0..=1)`.
    pub(crate) callout_drag_expand: Option<(usize, usize, f32)>,
    /// Post-drop settle-in and neighbor FLIP animation after releasing a block drag.
    pub(crate) block_drop: Option<block_anim::BlockDropAnim>,
    /// Start time of the current async loading pulse (cards / diagrams), `None` when idle.
    pub(crate) loading_epoch: Option<Instant>,
    /// Smooth viewport scroll controller that keeps the caret in view.
    pub(crate) caret_scroll: scroll::CaretScroll,
    /// Brief paint-only highlight pulse on the target heading after an outline jump.
    pub(crate) jump_flash: Option<scroll::JumpFlash>,
    /// Brief paint-only highlight pulse over the affected range after an undo or redo.
    pub(crate) edit_flash: Option<scroll::EditFlash>,
    /// Paint-only spotlight dim state for typewriter mode.
    pub(crate) focus_dim: scroll::FocusDim,
}

impl EditorAnim {
    pub(crate) fn reset(&mut self) {
        self.last_frame = None;
        self.caret_visual = None;
        self.handle = None;
        self.block_lift = None;
        self.checkboxes.clear();
        self.block_spawn = None;
        self.callout_fold = None;
        self.block_delete = None;
        self.callout_drag_expand = None;
        self.block_drop = None;
        self.loading_epoch = None;
        self.caret_scroll.cancel();
        self.jump_flash = None;
        self.edit_flash = None;
        self.focus_dim.reset();
    }

    pub(crate) fn trigger_checkbox(&mut self, line: usize, target_checked: bool) {
        let start = if target_checked { 0.0 } else { 1.0 };
        if let Some(entry) = self.checkboxes.iter_mut().find(|(l, _, _)| *l == line) {
            entry.2 = target_checked;
        } else {
            self.checkboxes.push((line, start, target_checked));
        }
    }

    pub(crate) fn checkbox_progress(&self, line: usize, checked: bool) -> f32 {
        self.checkboxes
            .iter()
            .find(|(l, _, _)| *l == line)
            .map_or(if checked { 1.0 } else { 0.0 }, |&(_, p, _)| p)
    }
}

impl Editor {
    /// Caret opacity (`0.0..=1.0`) for smooth breathing blink, and how long until the next wake:
    /// - `None`: blinking is off (no wake needed);
    /// - `Some(Duration::ZERO)`: currently fading (needs the next animation frame);
    /// - `Some(d)`: holding solid on or off (sleep `d` before waking).
    pub(crate) fn caret_blink_state(&self, cx: &App) -> (f32, Option<Duration>) {
        let blinking = cx.try_global::<CaretBlink>().is_none_or(|b| b.0);
        if !blinking {
            return (1.0, None);
        }
        let elapsed = self.blink_epoch.elapsed().as_millis();
        if elapsed < BLINK_HOLD_INITIAL {
            let rem = (BLINK_HOLD_INITIAL - elapsed).max(16) as u64;
            return (1.0, Some(Duration::from_millis(rem)));
        }
        let t = (elapsed - BLINK_HOLD_INITIAL) % BLINK_CYCLE_MS;
        let off_end = BLINK_FADE_MS + BLINK_OFF_MS;
        let fade_in_end = off_end + BLINK_FADE_MS;
        if t < BLINK_FADE_MS {
            let p = t as f32 / BLINK_FADE_MS as f32;
            let alpha = 0.5 * (1.0 + (std::f32::consts::PI * p).cos());
            (alpha, Some(Duration::ZERO))
        } else if t < off_end {
            let rem = (off_end - t).max(16) as u64;
            (0.0, Some(Duration::from_millis(rem)))
        } else if t < fade_in_end {
            let p = (t - off_end) as f32 / BLINK_FADE_MS as f32;
            let alpha = 0.5 * (1.0 - (std::f32::consts::PI * p).cos());
            (alpha, Some(Duration::ZERO))
        } else {
            let rem = (BLINK_CYCLE_MS - t).max(16) as u64;
            (1.0, Some(Duration::from_millis(rem)))
        }
    }

    pub(super) fn start_callout_fold_anim(&self, line_start: usize, folding: bool) {
        if !self.live {
            return;
        }
        let Some(prev_layout) = self.layout.clone() else {
            return;
        };
        let Some(prev_card) = prev_layout
            .callout_boxes
            .iter()
            .find(|c| c.start == line_start)
        else {
            return;
        };
        if prev_card.folded == folding || prev_card.last <= prev_card.first {
            return;
        }
        let mut anim = self.anim.borrow_mut();
        let (from_bottom, prev_total) =
            match anim.callout_fold.as_ref().filter(|a| a.start == line_start) {
                Some(active) => {
                    let e = block_anim::ease_out_cubic(active.progress.clamp(0.0, 1.0));
                    let cur_b = active.from_bottom + (prev_card.bottom - active.from_bottom) * e;
                    let cur_t = active.prev_total_height
                        + (prev_layout.total_height - active.prev_total_height) * e;
                    (cur_b, cur_t)
                }
                None => (prev_card.bottom, prev_layout.total_height),
            };
        anim.callout_fold = Some(block_anim::CalloutFoldAnim::new(
            line_start,
            folding,
            prev_layout,
            from_bottom,
            prev_total,
        ));
    }
}
