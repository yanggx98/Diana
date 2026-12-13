use super::*;

impl PetView {
    pub(super) fn cancel_drag(&mut self) {
        self.pet_hold_task = None;
        if let Some(drag) = self.drag.take()
            && drag.moved
        {
            let now = self.now_ms();
            if let Some(pet) = self.pet_mut(drag.species) {
                pet.end_drag(0.0, 0.0, now);
            }
        }
    }

    pub(super) fn on_left_down(
        &mut self,
        species: PetSpecies,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let now = self.now_ms();
        let Some(pet) = self.pet_mut(species) else {
            return;
        };
        let start_x = pet.offset_x;
        let start_y = pet.offset_y;
        pet.last_activity_ms = now;

        self.prop = self.prop_mode.resolve_now();
        self.drag = Some(DragSession {
            species,
            down_pos: event.position,
            start_x,
            start_y,
            last_pos: event.position,
            last_at: Instant::now(),
            vx: 0.0,
            vy: 0.0,
            moved: false,
            pet_triggered: false,
        });
        self.pet_hold_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PET_HOLD_DURATION).await;
            this.update(cx, |this, cx| {
                let Some(drag) = this.drag.as_mut() else {
                    return;
                };
                if drag.moved || drag.species != species {
                    return;
                }
                drag.pet_triggered = true;
                let now = this.now_ms();
                if let Some(pet) = this.pet_mut(species) {
                    pet.on_pet(now);
                }
                this.sync_timer(cx);
                cx.notify();
            })
            .ok();
        }));
        self.sync_timer(cx);
        cx.notify();
    }

    pub(super) fn on_right_down(&mut self, species: PetSpecies, cx: &mut Context<Self>) {
        self.pet_hold_task = None;
        let now = self.now_ms();
        self.prop = self.prop_mode.resolve_now();
        if let Some(pet) = self.pet_mut(species) {
            pet.on_feed(now);
        }
        self.sync_timer(cx);
        cx.notify();
    }

    pub(super) fn on_drag_move(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let now = self.now_ms();
        let max_travel_x = self.max_travel_x;
        let (species, started_now, target_x, target_y) = {
            let Some(drag) = self.drag.as_mut() else {
                return;
            };
            let dx_total = f32::from(pos.x - drag.down_pos.x);
            let dy_total = f32::from(pos.y - drag.down_pos.y);

            let mut started_now = false;
            if !drag.moved && dx_total.hypot(dy_total) >= DRAG_THRESHOLD_PX {
                drag.moved = true;
                started_now = true;
            }
            if !drag.moved {
                return;
            }

            let now_inst = Instant::now();
            let dt = now_inst
                .duration_since(drag.last_at)
                .as_secs_f32()
                .max(0.004);
            let step_dx = f32::from(pos.x - drag.last_pos.x);
            let step_dy = f32::from(pos.y - drag.last_pos.y);
            drag.vx = drag.vx * 0.45 + (step_dx / dt) * 0.55;
            drag.vy = drag.vy * 0.45 + (step_dy / dt) * 0.55;
            drag.last_pos = pos;
            drag.last_at = now_inst;

            (
                drag.species,
                started_now,
                drag.start_x + dx_total,
                drag.start_y + dy_total,
            )
        };

        if started_now {
            self.pet_hold_task = None;
            // Option B: detaching a pet drops any riders stacked above it into gravity.
            detach_stack(&mut self.pets, species, now);
            if let Some(pet) = self.pet_mut(species) {
                pet.begin_drag(now);
            }
        }
        let max_lift_y = if self.roam_blocks {
            self.max_lift_y
        } else {
            MAX_LIFT_PX
        };
        if let Some(pet) = self.pet_mut(species) {
            pet.drag_to_bounded(target_x, target_y, max_travel_x, max_lift_y);
        }
        self.sync_timer(cx);
        cx.notify();
    }

    pub(super) fn on_drag_end(&mut self, cx: &mut Context<Self>) {
        self.pet_hold_task = None;
        let Some(drag) = self.drag.take() else {
            return;
        };
        let now = self.now_ms();
        if drag.moved {
            let stale = drag.last_at.elapsed() > Duration::from_millis(45);
            let (vx, vy) = if stale {
                (0.0, 0.0)
            } else {
                (drag.vx * 0.75, drag.vy * 0.75)
            };
            if try_snap_stack_for_style(&mut self.pets, drag.species, vx, vy, now, self.style)
                .is_none()
                && let Some(pet) = self.pet_mut(drag.species)
            {
                pet.end_drag(vx, vy, now);
            }
        } else if !drag.pet_triggered
            && let Some(pet) = self.pet_mut(drag.species)
        {
            pet.on_poke(now);
        }
        self.sync_timer(cx);
        cx.notify();
    }
}
