use super::*;

impl PetView {
    pub(super) fn now_ms(&self) -> u64 {
        self.started_at.elapsed().as_millis() as u64
    }

    fn desired_tick_mode(&self) -> TickMode {
        let mut mode = self.pets.iter().fold(TickMode::Off, |acc, p| {
            acc.combine(p.tick_mode(self.visible, self.window_active))
        });
        if self.visible && self.window_active && self.prop_state.is_reacting(self.now_ms()) {
            mode = mode.combine(TickMode::Active);
        }
        mode
    }

    pub(super) fn sync_timer(&mut self, cx: &mut Context<Self>) {
        let target = self.desired_tick_mode();
        if target == self.tick_mode {
            return;
        }
        self.tick_mode = target;
        self.tick_task = None;

        let Some(interval_ms) = target.interval_ms() else {
            return;
        };
        let interval = Duration::from_millis(interval_ms);
        self.tick_task = Some(cx.spawn(async move |this, cx| {
            let mut last = Instant::now();
            loop {
                cx.background_executor().timer(interval).await;
                let dt = last.elapsed().as_secs_f32();
                last = Instant::now();
                let keep_going = this
                    .update(cx, |this, cx| {
                        let now = this.now_ms();
                        let max_travel = this.max_travel_x;
                        let max_lift = if this.roam_blocks {
                            this.max_lift_y
                        } else {
                            MAX_LIFT_PX
                        };
                        let ledges = this.ledges.clone();
                        let roam_blocks = this.roam_blocks;
                        let step_anim =
                            this.tick_mode != TickMode::Physics || this.prop_tick.is_multiple_of(6);
                        this.prop_tick = this.prop_tick.wrapping_add(1);
                        for pet in &mut this.pets {
                            if pet.airborne {
                                pet.step_physics_with_ledges(dt, max_travel, max_lift, &ledges);
                            }
                            if step_anim {
                                pet.step_tick(now);
                            }
                        }
                        step_roster_ecology_with_ledges(
                            &mut this.pets,
                            dt,
                            now,
                            max_travel,
                            max_lift,
                            &ledges,
                            roam_blocks,
                        );
                        sync_stack_positions_for_style(&mut this.pets, this.style);
                        if this.prop_tick.is_multiple_of(600) {
                            this.prop = this.prop_mode.resolve_now();
                        }
                        let next_mode = this.desired_tick_mode();
                        cx.notify();
                        if next_mode != this.tick_mode {
                            this.sync_timer(cx);
                            return false;
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }
}
