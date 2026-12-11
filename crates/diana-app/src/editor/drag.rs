//! Paint-only displacement for a handle gesture.

use std::time::{Duration, Instant};

use gpui::{Pixels, ease_in_out};

const DURATION: Duration = Duration::from_millis(140);

fn displacement(
    index: usize,
    from: usize,
    group_len: usize,
    slot: usize,
    extent: Pixels,
) -> Pixels {
    let from_end = from + group_len.max(1);
    if from_end <= index && index < slot {
        -extent
    } else if slot <= index && index < from {
        extent
    } else {
        Pixels::ZERO
    }
}

#[derive(Clone, Copy)]
struct Shift {
    start: Pixels,
    target: Pixels,
    since: Instant,
}

impl Shift {
    fn at(self, now: Instant) -> Pixels {
        let t = now.saturating_duration_since(self.since).as_secs_f32() / DURATION.as_secs_f32();
        self.start + (self.target - self.start) * ease_in_out(t.min(1.0))
    }

    fn moving(self, now: Instant) -> bool {
        self.start != self.target && now.saturating_duration_since(self.since) < DURATION
    }
}

#[derive(Clone, Default)]
pub(super) struct DragMotion {
    shifts: Vec<Shift>,
    destination: Option<(usize, usize, usize, usize, Pixels)>,
}

impl DragMotion {
    pub fn retarget(
        &mut self,
        count: usize,
        from: usize,
        group_len: usize,
        slot: usize,
        extent: Pixels,
        now: Instant,
    ) {
        let destination = (count, from, group_len, slot, extent);
        if self.destination == Some(destination) {
            return;
        }
        self.destination = Some(destination);
        self.shifts.resize(
            count,
            Shift {
                start: Pixels::ZERO,
                target: Pixels::ZERO,
                since: now,
            },
        );
        for (index, shift) in self.shifts.iter_mut().enumerate() {
            let target = displacement(index, from, group_len, slot, extent);
            if target != shift.target {
                *shift = Shift {
                    start: shift.at(now),
                    target,
                    since: now,
                };
            }
        }
    }

    pub fn offset(&self, index: usize, now: Instant) -> Pixels {
        self.shifts
            .get(index)
            .map_or(Pixels::ZERO, |shift| shift.at(now))
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.shifts.iter().any(|shift| shift.moving(now))
    }

    pub fn clear(&mut self) {
        self.shifts.clear();
        self.destination = None;
    }
}

/// Keeps the lifted item's leading edge anchored in window coordinates during scrolling.
pub(super) fn card_offset(pointer: Pixels, grab_offset: Pixels, source_edge: Pixels) -> Pixels {
    pointer - grab_offset - source_edge
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    #[test]
    fn only_items_between_source_and_slot_make_room() {
        let offsets = |from, slot| {
            (0..5)
                .map(|i| f32::from(displacement(i, from, 1, slot, px(42.0))))
                .collect::<Vec<_>>()
        };
        assert_eq!(offsets(1, 4), [0., 0., -42., -42., 0.]);
        assert_eq!(offsets(3, 1), [0., 42., 42., 0., 0.]);
        assert_eq!(offsets(0, 5), [0., -42., -42., -42., -42.]);
        assert_eq!(offsets(2, 2), [0.; 5]);
        assert_eq!(offsets(2, 3), [0.; 5]);
    }

    #[test]
    fn retargeting_is_continuous_and_clear_removes_all_offsets() {
        let mut motion = DragMotion::default();
        let now = Instant::now();
        let half = now + DURATION / 2;
        motion.retarget(4, 0, 1, 3, px(42.0), now);
        let intermediate = motion.offset(1, half);
        assert!(intermediate < Pixels::ZERO && intermediate > px(-42.0));
        motion.retarget(4, 0, 1, 4, px(42.0), half);
        assert_eq!(motion.offset(1, now + DURATION), px(-42.0));
        let target = motion.offset(2, half);
        motion.retarget(4, 0, 1, 1, px(42.0), half);
        assert_eq!(motion.offset(2, half), target);
        assert!(motion.moving(half));
        assert!(!motion.moving(half + DURATION));
        motion.clear();
        assert_eq!(motion.offset(2, half), Pixels::ZERO);
        assert!(!motion.moving(half));
    }

    #[test]
    fn scrolling_does_not_move_the_cards_window_position() {
        let expected = px(115.0);
        for source in [px(10.0), px(-60.0), px(140.0)] {
            assert_eq!(source + card_offset(px(120.0), px(5.0), source), expected);
        }
    }
}
