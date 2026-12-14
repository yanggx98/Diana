use super::*;

impl PetView {
    pub(super) fn pet_home_right(&self) -> f32 {
        if self.prop.is_some() {
            PET_HOME_RIGHT_WITH_PROP
        } else {
            RIGHT_MARGIN
        }
    }

    /// Synchronizes visibility, active species list, habitat prop mode, pixel style, and block
    /// roaming preference.
    pub fn sync_config(
        &mut self,
        visible: bool,
        species: &[PetSpecies],
        prop_mode: HabitatPropMode,
        style: PetStyle,
        roam_blocks: bool,
        cx: &mut Context<Self>,
    ) {
        let effective_visible = visible && !species.is_empty();
        let species_changed = self.pets.len() != species.len()
            || self
                .pets
                .iter()
                .zip(species.iter())
                .any(|(p, &s)| p.species != s);
        let prop_changed = self.prop_mode != prop_mode;
        let style_changed = self.style != style;
        let roam_changed = self.roam_blocks != roam_blocks;

        if self.visible == effective_visible
            && !species_changed
            && !prop_changed
            && !style_changed
            && !roam_changed
        {
            return;
        }

        if roam_changed {
            self.roam_blocks = roam_blocks;
            if !roam_blocks {
                sync_perches(&mut self.pets, &[], 0.0, 0.016, false);
                sync_stack_positions_for_style(&mut self.pets, self.style);
            }
        }

        if style_changed {
            self.style = style;
            sync_stack_positions_for_style(&mut self.pets, style);
        }

        if prop_changed {
            self.prop_mode = prop_mode;
            self.prop = prop_mode.resolve_now();
        }

        if species_changed {
            let now = self.now_ms();
            let mut next = Vec::with_capacity(species.len());
            for (i, &sp) in species.iter().enumerate() {
                if let Some(existing) = self.pets.iter().find(|p| p.species == sp) {
                    next.push(existing.clone());
                } else {
                    let home_x = (-(i as f32) * SLOT_SPACING).max(-self.max_travel_x);
                    next.push(PetState::for_species(sp, now, home_x));
                }
            }
            if let Some(drag) = &self.drag
                && !species.contains(&drag.species)
            {
                self.drag = None;
                self.pet_hold_task = None;
            }
            self.pets = next;
            sync_stack_positions_for_style(&mut self.pets, self.style);
        }

        self.visible = effective_visible;
        if !effective_visible {
            self.cancel_drag();
        } else {
            self.prop = self.prop_mode.resolve_now();
        }
        self.sync_timer(cx);
        cx.notify();
    }

    /// Pauses animations when the window loses focus and resumes on activation.
    pub fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.window_active == active {
            return;
        }
        self.window_active = active;
        if !active {
            self.cancel_drag();
        } else {
            self.prop = self.prop_mode.resolve_now();
        }
        self.sync_timer(cx);
        cx.notify();
    }

    /// Synchronizes visible document block ledges and scroll movement from the active editor.
    pub fn sync_world(
        &mut self,
        perches: Vec<crate::editor::EditorPerch>,
        scroll_y: Pixels,
        cx: &mut Context<Self>,
    ) {
        if !self.visible {
            self.raw_perches.clear();
            self.ledges.clear();
            self.last_scroll_y = None;
            return;
        }
        let scroll_f = f32::from(scroll_y);
        let scroll_dy = self.last_scroll_y.map_or(0.0, |prev| scroll_f - prev);
        self.last_scroll_y = Some(scroll_f);
        let dt = self.last_world_sync.elapsed().as_secs_f32().max(0.012);
        self.last_world_sync = Instant::now();

        self.raw_perches = perches;
        self.rebuild_ledges();
        if sync_perches(
            &mut self.pets,
            &self.ledges,
            scroll_dy,
            dt,
            self.roam_blocks,
        ) {
            sync_stack_positions_for_style(&mut self.pets, self.style);
            self.sync_timer(cx);
        }
    }

    pub(super) fn rebuild_ledges(&mut self) {
        self.ledges.clear();
        if !self.roam_blocks {
            return;
        }
        let Some(bounds) = self.pane_bounds else {
            return;
        };
        let home_right = self.pet_home_right();
        let anchor_right = f32::from(bounds.right()) - home_right;
        let anchor_bottom = f32::from(bounds.bottom()) - BOTTOM_MARGIN;
        let pane_top = f32::from(bounds.top());
        let pet_h = (self.style.grid_height() + BUBBLE_ROWS) as f32 * PX;
        let min_x = -self.max_travel_x.max(0.0);

        for p in &self.raw_perches {
            let y_win = f32::from(p.y);
            if y_win - pet_h < pane_top + 12.0 {
                continue;
            }
            let ledge_y = y_win - anchor_bottom;
            if ledge_y > -24.0 {
                continue;
            }
            let left_x = (f32::from(p.left_x) + PET_W - anchor_right).clamp(min_x, 0.0);
            let right_x = (f32::from(p.right_x) - anchor_right).clamp(min_x, 0.0);
            if right_x - left_x >= 4.0 {
                self.ledges.push(PerchLedge {
                    id: p.id,
                    left_x,
                    right_x,
                    y: ledge_y,
                });
            }
        }
    }

    /// Notifies all active pets that the user typed or edited the note.
    pub fn on_typing(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        let now = self.now_ms();
        for pet in &mut self.pets {
            pet.on_typing(now);
        }
        self.sync_timer(cx);
        cx.notify();
    }

    /// Notifies all active pets of a small writing milestone (note saved, etc.).
    pub fn on_celebrate(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        let now = self.now_ms();
        for pet in &mut self.pets {
            pet.on_celebrate(now);
        }
        self.sync_timer(cx);
        cx.notify();
    }

    pub(super) fn on_prop_click(&mut self, cx: &mut Context<Self>) {
        let Some(prop) = self.prop else {
            return;
        };
        let now = self.now_ms();
        self.prop_state.on_click(prop, now);
        self.sync_timer(cx);
        cx.notify();
    }

    pub(super) fn pet_mut(&mut self, species: PetSpecies) -> Option<&mut PetState> {
        self.pets.iter_mut().find(|p| p.species == species)
    }
}
