//! "Shake the mouse to open" (off by default): quick movement left and right,
//! several times. Works where an app can ask where the pointer is, which is
//! Windows and X11; Wayland tells an app only about its own windows.

use std::collections::VecDeque;

/// Each stroke is at least this long, in logical pixels, and all of them
/// together no longer than `WITHIN` seconds.
const STROKE: f64 = 90.0;
const TURNS: usize = 4;
const WITHIN: f64 = 0.9;
/// Drawing or scrubbing goes on for a while: after a shake, a pause.
const PAUSE: f64 = 1.5;

#[derive(Debug, Default)]
pub struct Shake {
    /// The place furthest in the present direction, and that direction.
    edge: f64,
    way: f64,
    /// When each turn that followed a full stroke was made.
    turns: VecDeque<f64>,
    quiet_until: f64,
}

impl Shake {
    /// The pointer is at `x` at `now` (seconds). True once per shake.
    pub fn at(&mut self, x: f64, now: f64) -> bool {
        if self.way == 0.0 {
            (self.edge, self.way) = (x, 1.0);
        }
        let on = (x - self.edge) * self.way;
        if on >= 0.0 {
            self.edge = x;
        } else if -on >= STROKE {
            (self.edge, self.way) = (x, -self.way);
            self.turns.push_back(now);
        }
        while self.turns.front().is_some_and(|t| now - t > WITHIN) {
            self.turns.pop_front();
        }
        if self.turns.len() < TURNS || now < self.quiet_until {
            return false;
        }
        self.turns.clear();
        self.quiet_until = now + PAUSE;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shakes seen while the pointer goes through `xs`, one every `step` seconds.
    fn shakes(xs: impl IntoIterator<Item = f64>, step: f64) -> usize {
        let mut shake = Shake::default();
        xs.into_iter()
            .enumerate()
            .filter(|(i, x)| shake.at(*x, *i as f64 * step))
            .count()
    }

    fn zigzag(width: f64, strokes: usize) -> impl Iterator<Item = f64> {
        (0..strokes * 4).map(move |i| {
            let (stroke, part) = (i / 4, (i % 4) as f64 / 4.0);
            width * if stroke % 2 == 0 { part } else { 1.0 - part }
        })
    }

    #[test]
    fn a_quick_shake_counts_once() {
        assert_eq!(shakes(zigzag(300.0, 7), 0.04), 1);
    }

    #[test]
    fn slow_small_or_one_way_movement_does_not() {
        assert_eq!(shakes(zigzag(300.0, 12), 0.12), 0, "slow back and forth");
        assert_eq!(shakes(zigzag(60.0, 12), 0.04), 0, "small");
        assert_eq!(
            shakes((0..50).map(|i| f64::from(i) * 60.0), 0.04),
            0,
            "across the screen"
        );
        assert_eq!(shakes(zigzag(300.0, 3), 0.04), 0, "there and back");
    }
}
