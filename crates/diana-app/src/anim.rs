//! A value that eases between 0 and 1 over a fixed time, for the transitions of minimal mode.
//! It only holds the numbers; whoever owns it steps it once per frame.

use gpui::ease_in_out;

/// Moves at a constant speed toward its target (1 when on, 0 when off), so turning it round
/// halfway goes back the way it came instead of starting over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anim {
    /// Progress from 0 to 1, linear in time.
    value: f32,
    target: f32,
    /// Seconds from one end to the other.
    seconds: f32,
}

impl Anim {
    /// An animation that is off, taking `seconds` for the whole way.
    pub fn new(seconds: f32) -> Self {
        Self {
            value: 0.0,
            target: 0.0,
            seconds,
        }
    }

    /// Whether it is heading for (or at) the on end.
    pub fn target_on(&self) -> bool {
        self.target > 0.5
    }

    pub fn set_target(&mut self, on: bool) {
        self.target = if on { 1.0 } else { 0.0 };
    }

    /// Jumps to the off end and stays there.
    pub fn reset(&mut self) {
        self.value = 0.0;
        self.target = 0.0;
    }

    /// Jumps immediately to `on` (1.0) or off (0.0) without animating.
    pub fn snap(&mut self, on: bool) {
        let v = if on { 1.0 } else { 0.0 };
        self.value = v;
        self.target = v;
    }

    /// Moves `dt` seconds along. Returns whether it is still moving.
    pub fn step(&mut self, dt: f32) -> bool {
        let by = dt / self.seconds;
        if self.value < self.target {
            self.value = (self.value + by).min(self.target);
        } else if self.value > self.target {
            self.value = (self.value - by).max(self.target);
        }
        self.value != self.target
    }

    /// The progress with the easing applied: 0 at the off end, 1 at the on end.
    pub fn eased(&self) -> f32 {
        ease_in_out(self.value)
    }

    /// Whether it has arrived (it is not moving).
    #[cfg(test)]
    pub fn settled(&self) -> bool {
        self.value == self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_arrives_in_the_given_time_and_stops() {
        let mut a = Anim::new(0.2);
        assert!(a.settled() && a.eased() == 0.0 && !a.target_on());
        a.set_target(true);
        assert!(a.target_on() && !a.settled());
        assert!(a.step(0.1));
        let half = a.eased();
        assert!(half > 0.0 && half < 1.0);
        assert!(!a.step(0.1));
        assert_eq!(a.eased(), 1.0);
        // it does not overshoot, and a settled one stays put
        assert!(!a.step(1.0));
        assert_eq!(a.eased(), 1.0);
    }

    #[test]
    fn turning_round_halfway_comes_back_from_where_it_was() {
        let mut a = Anim::new(1.0);
        a.set_target(true);
        a.step(0.25);
        let at = a.eased();
        a.set_target(false);
        assert!(a.step(0.1));
        assert!(a.eased() < at, "it goes back, not on");
        // 0.25 forward and 0.25 back: the whole way home
        assert!(a.step(0.1));
        assert!(!a.step(0.1));
        assert_eq!(a.eased(), 0.0);
    }

    #[test]
    fn easing_is_slow_at_the_ends_and_reset_goes_to_the_off_end() {
        let mut a = Anim::new(1.0);
        a.set_target(true);
        a.step(0.1);
        assert!(a.eased() < 0.1, "slow start");
        a.step(0.8);
        assert!(a.eased() > 0.9);
        a.reset();
        assert!(a.settled() && a.eased() == 0.0 && !a.target_on());
    }
}
