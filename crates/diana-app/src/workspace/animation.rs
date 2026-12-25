use super::*;

pub(super) struct WorkspaceAnimation {
    /// Bumped each time `view` changes so the Source/Live segmented pill slides smoothly.
    pub(super) view_seq: usize,
    /// Outline expand/collapse transition (1 = expanded, 0 = collapsed).
    pub(super) outline: Anim,
    /// Smoothed vertical offset (in px) of the active-heading indicator bar in the outline.
    outline_indicator_y: Option<f32>,
    outline_indicator_target: f32,
    /// Scroll handle for the outline panel so long outlines keep the active heading in view.
    pub(super) outline_scroll: ScrollHandle,
    /// Heading temporarily locked after clicking an outline item, cleared on manual scroll.
    outline_lock: Option<usize>,
    outline_lock_scroll_y: Option<Pixels>,
    last_auto_scrolled_heading: Option<usize>,
    /// Minimal mode: 1 is on. The title bar, toolbar, status bar, sidebar and Git panel fold away
    /// with it (see `set_minimal`).
    pub(super) minimal: Anim,
    /// The title bar, toolbar and status shown over the note while minimal.
    pub(super) peek: Anim,
    /// Waiting to hide the peek after the mouse left it.
    pub(super) peek_close: Option<Task<()>>,
    last_frame: Option<Instant>,
}

impl WorkspaceAnimation {
    pub(super) fn new() -> Self {
        let mut outline = Anim::new(OUTLINE_SECONDS);
        outline.snap(true);
        Self {
            view_seq: 0,
            outline,
            outline_indicator_y: None,
            outline_indicator_target: 0.0,
            outline_scroll: ScrollHandle::new(),
            outline_lock: None,
            outline_lock_scroll_y: None,
            last_auto_scrolled_heading: None,
            minimal: Anim::new(MINIMAL_SECONDS),
            peek: Anim::new(PEEK_SECONDS),
            peek_close: None,
            last_frame: None,
        }
    }

    pub(super) fn reset_indicator(&mut self) {
        self.outline_indicator_y = None;
        self.outline_lock = None;
        self.outline_lock_scroll_y = None;
        self.last_auto_scrolled_heading = None;
    }

    pub(super) fn lock_outline_heading(&mut self, index: usize, scroll_y: Pixels) {
        self.outline_lock = Some(index);
        self.outline_lock_scroll_y = Some(scroll_y);
    }

    pub(super) fn clear_outline_lock(&mut self) {
        self.outline_lock = None;
        self.outline_lock_scroll_y = None;
    }

    pub(super) fn resolve_outline_heading(
        &mut self,
        spy_active: usize,
        scroll_y: Pixels,
        caret_scrolling: bool,
    ) -> usize {
        let Some(locked) = self.outline_lock else {
            return spy_active;
        };
        if caret_scrolling {
            self.outline_lock_scroll_y = Some(scroll_y);
            return locked;
        }
        if self
            .outline_lock_scroll_y
            .is_some_and(|y| (scroll_y - y).abs() > px(2.0))
        {
            self.clear_outline_lock();
            spy_active
        } else {
            locked
        }
    }

    pub(super) fn auto_scroll_outline(&mut self, active: usize) {
        if self.last_auto_scrolled_heading == Some(active) {
            return;
        }
        let view_h = self.outline_scroll.bounds().size.height;
        if view_h <= Pixels::ZERO {
            return;
        }
        let max_scroll = self.outline_scroll.max_offset().y.max(Pixels::ZERO);
        if max_scroll > Pixels::ZERO {
            let row_top = px(active as f32 * OUTLINE_ROW_HEIGHT);
            let row_bottom = row_top + px(OUTLINE_ROW_HEIGHT);
            let margin = px(OUTLINE_ROW_HEIGHT);
            let cur = self.outline_scroll.offset();
            let cur_top = -cur.y;
            if row_top < cur_top + margin {
                let new_top = (row_top - margin).max(Pixels::ZERO);
                self.outline_scroll.set_offset(gpui::point(cur.x, -new_top));
            } else if row_bottom > cur_top + view_h - margin {
                let new_top = (row_bottom + margin - view_h).min(max_scroll);
                self.outline_scroll.set_offset(gpui::point(cur.x, -new_top));
            }
        }
        self.last_auto_scrolled_heading = Some(active);
    }

    pub(super) fn target_indicator(&mut self, target: f32) -> f32 {
        self.outline_indicator_target = target;
        *self.outline_indicator_y.get_or_insert(target)
    }

    fn advance(&mut self, dt: f32) -> bool {
        let moving_minimal = self.minimal.step(dt);
        let moving_peek = self.peek.step(dt);
        let moving_outline = self.outline.step(dt);
        let moving_indicator = if let Some(cur) = self.outline_indicator_y.as_mut() {
            let diff = self.outline_indicator_target - *cur;
            if diff.abs() < 0.25 {
                *cur = self.outline_indicator_target;
                false
            } else {
                let factor = 1.0 - (-18.0 * dt).exp();
                *cur += diff * factor;
                true
            }
        } else {
            false
        };
        moving_minimal || moving_peek || moving_outline || moving_indicator
    }
}

impl Workspace {
    /// Adds a mouse wheel step to the smooth scroll. The step becomes speed, so several steps in
    /// a row add up, and friction then slows the note down to a stop.
    pub(super) fn smooth_scroll(
        &mut self,
        delta: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.animation.clear_outline_lock();
        if let Some(editor) = self.session.editor() {
            editor.read(cx).on_manual_scroll();
        }
        let speed = crate::settings::scroll_speed(cx);
        self.scroll_velocity = (self.scroll_velocity + f32::from(delta) * speed * SCROLL_FRICTION)
            .clamp(-SCROLL_MAX_SPEED, SCROLL_MAX_SPEED);
        if !self.scroll_animating {
            self.scroll_animating = true;
            // start with one frame's worth of time so the first step moves at once
            self.scroll_last = Instant::now() - Duration::from_millis(16);
            self.step_scroll(window, cx);
        }
    }

    /// One frame of the smooth scroll, advanced by the real time since the last one.
    fn step_scroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .session
            .editor()
            .is_some_and(|e| e.read(cx).is_caret_scrolling())
        {
            self.scroll_velocity = 0.0;
            self.scroll_animating = false;
            return;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.scroll_last).as_secs_f32().min(0.05);
        self.scroll_last = now;
        let decay = (-SCROLL_FRICTION * dt).exp();
        let travel = self.scroll_velocity * (1.0 - decay) / SCROLL_FRICTION;
        self.scroll_velocity *= decay;

        let mut offset = self.session.scroll.offset();
        let furthest = -self.session.scroll.max_offset().y;
        let wanted = offset.y + px(travel);
        offset.y = wanted.min(Pixels::ZERO).max(furthest);
        if offset.y != wanted {
            // reached the top or the bottom
            self.scroll_velocity = 0.0;
        }
        self.session.scroll.set_offset(offset);
        window.refresh();
        cx.notify();

        if self.scroll_velocity.abs() < 8.0 {
            self.scroll_velocity = 0.0;
            self.scroll_animating = false;
            return;
        }
        let this = cx.entity();
        window.on_next_frame(move |window, cx| {
            this.update(cx, |this, cx| this.step_scroll(window, cx));
        });
    }

    /// Turns minimal mode (the sidebar folded away) on or off, with the transition. It hides the
    /// sidebar, the title bar, the toolbar and the Git panel (each keeps its own open or
    /// closed state for when it ends) and shows the note's name above its text.
    pub(super) fn set_minimal(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.animation.minimal.target_on() == on {
            return;
        }
        self.animation.minimal.set_target(on);
        self.remember(|c| c.minimal_mode = Some(on));
        // the peek is part of minimal mode only; it starts over each time
        self.animation.peek.reset();
        self.animation.peek_close = None;
        self.kick_animation(window, cx);
        self.focus_editor_or_root(window, cx);
        cx.notify();
    }

    pub(super) fn toggle_minimal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_minimal(!self.animation.minimal.target_on(), window, cx);
    }

    pub(super) fn set_view(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        if self.view != mode {
            self.view = mode;
            self.animation.view_seq = self.animation.view_seq.wrapping_add(1);
        }
        let live = mode == ViewMode::Live;
        if let Some(editor) = self.session.editor() {
            editor.update(cx, |e, cx| e.set_live(live, cx));
        }
        cx.notify();
    }

    pub(super) fn toggle_view(&mut self, cx: &mut Context<Self>) {
        self.overlays.dismiss_handle_menus();
        self.prop_edit = None;
        let mode = match self.view {
            ViewMode::Source => ViewMode::Live,
            ViewMode::Live => ViewMode::Source,
        };
        self.set_view(mode, cx);
    }

    /// The mouse is at the top edge or over the peek: show it, and keep it.
    pub(super) fn open_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.animation.peek_close = None;
        if self.animation.minimal.target_on() && !self.animation.peek.target_on() {
            self.animation.peek.set_target(true);
            self.kick_animation(window, cx);
        }
    }

    /// The mouse moved to `y` px below the top of the window. At the very top (while minimal
    /// mode is fully on) it brings the peek in; once it is below the peek the peek is hidden
    /// after a short wait. Going by the position keeps the peek steady where a hover would be
    /// lost: over the draggable title and over the buttons.
    pub(super) fn on_pointer_move(
        &mut self,
        y: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.animation.minimal.target_on() || self.animation.minimal.eased() < 1.0 {
            return;
        }
        let y = f32::from(y);
        if y <= PEEK_ZONE_HEIGHT {
            self.open_peek(window, cx);
        } else if self.animation.peek.target_on() {
            if y <= PEEK_HEIGHT + PEEK_SLACK {
                self.animation.peek_close = None;
            } else if self.animation.peek_close.is_none() {
                self.schedule_peek_close(window, cx);
            }
        }
    }

    /// The mouse left the peek: hide it after a short wait, unless it comes back (or a menu or
    /// dialog opened from it is still up).
    pub(super) fn schedule_peek_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.animation.peek_close = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(PEEK_CLOSE_DELAY).await;
            this.update_in(cx, |this, window, cx| {
                this.animation.peek_close = None;
                if !this.overlays.is_covering() {
                    this.animation.peek.set_target(false);
                    this.kick_animation(window, cx);
                }
            })
            .ok();
        }));
    }

    /// Starts the frame loop on the next frame without notifying synchronously (safe to call from
    /// `render`).
    pub(super) fn schedule_animation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.animation.last_frame.is_some() {
            return;
        }
        self.animation.last_frame = Some(Instant::now());
        let this = cx.entity();
        window.on_next_frame(move |window, cx| {
            this.update(cx, |this, cx| this.tick_animation(window, cx));
        });
    }

    /// Starts the frame loop that moves the transitions along (if it is not running).
    pub(super) fn kick_animation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.animation.last_frame.is_some() {
            return;
        }
        // start with one frame's worth of time so the first step moves at once
        self.animation.last_frame = Some(Instant::now() - Duration::from_millis(16));
        self.tick_animation(window, cx);
    }

    /// One frame of the transitions, advanced by the real time since the last one.
    fn tick_animation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let Some(previous) = self.animation.last_frame.as_mut() else {
            return;
        };
        let dt = now.duration_since(*previous).as_secs_f32().min(0.05);
        *previous = now;
        if self.advance_animations(dt, cx) {
            window.refresh();
            let this = cx.entity();
            window.on_next_frame(move |window, cx| {
                this.update(cx, |this, cx| this.tick_animation(window, cx));
            });
        } else {
            self.animation.last_frame = None;
        }
    }

    /// Moves the transitions on by `dt` seconds. Returns whether any is still going.
    pub(super) fn advance_animations(&mut self, dt: f32, cx: &mut Context<Self>) -> bool {
        let before = self.note_top_in_window(cx);
        let moving_workspace = self.animation.advance(dt);
        let moving_sidebar = self.sidebar.advance_animations(dt);
        let moving_lightbox = self
            .overlays
            .lightbox
            .as_mut()
            .is_some_and(|lb| lb.advance(dt));
        // a note scrolled down keeps its text at the same screen Y while chrome, padding and the
        // title block above it change height
        let shift = self.note_top_in_window(cx) - before;
        let mut offset = self.session.scroll.offset();
        if shift != 0.0 && offset.y < Pixels::ZERO {
            offset.y = (offset.y - px(shift)).min(Pixels::ZERO);
            self.session.scroll.set_offset(offset);
            if let Some(editor) = self.session.editor() {
                editor.update(cx, |e, _| e.sync_scroll_y(offset.y));
            }
        }
        cx.notify();
        moving_workspace || moving_sidebar || moving_lightbox
    }
}
