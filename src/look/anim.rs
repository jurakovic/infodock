//! Animations: values between 0 and 1 that move to a target over time with
//! an easing and are read at each frame. Pure; callers supply the clock and drive the frames.

use std::time::{Duration, Instant};

use crate::config::model::{Animations, BarMode, BarSettings};

/// The frame interval while something animates.
pub const FRAME: Duration = Duration::from_millis(16);

/// How long what fades in its place takes to show, a hint or a popup included, and how long it
/// takes to go: the two shorter durations of WinUI's controls. It shows to answer the pointer or
/// a click, so quickly, and goes slower, so a short crossing leaves something to be seen.
pub const ANSWER: Duration = Duration::from_millis(83);
pub const RELEASE: Duration = Duration::from_millis(167);
/// How long the bar takes into its place or out of it. It moves no farther than its own height,
/// so the shortest time Windows' motion guidance gives what comes into view, which is also the
/// one for what leaves it.
pub const RISE: Duration = Duration::from_millis(167);

/// Whether the bar animates: the setting, or the OS "animation effects" for `auto`.
pub fn enabled(setting: Animations, os: bool) -> bool {
    match setting {
        Animations::Auto => os,
        Animations::On => true,
        Animations::Off => false,
    }
}

/// How long a transition takes: `full`, or no time when nothing animates.
pub fn time(full: Duration, animate: bool) -> Duration {
    if animate { full } else { Duration::ZERO }
}

/// Whether the bar slides out before it takes `new`'s place: a docked bar that
/// changes edges does. The controller then leaves the redocking to the bar thread, which
/// redocks once the slide is done.
pub fn slides_out(old: &BarSettings, new: &BarSettings) -> bool {
    old.edge != new.edge && old.mode == BarMode::Docked && new.mode == BarMode::Docked
}

/// How something gets from one end to the other: the curves of Windows' motion guidance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Easing {
    /// Evenly: what fades in its place, where a curve would only make it look sudden.
    Linear,
    /// Fast at first, then slower and slower into its place: what comes into view, or moves
    /// within it.
    Decelerate,
    /// The mirror image, faster and faster: what leaves.
    Accelerate,
}

impl Easing {
    /// `t` (0–1 through an animation) eased.
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        // The key spline of WinUI's controls, cubic-bezier(0, 0, 0, 1), solved for the way: its
        // time is s³ and its way 3s² − 2s³. The other is cubic-bezier(1, 0, 1, 1).
        let decelerate = |t: f32| 3.0 * t.cbrt().powi(2) - 2.0 * t;
        match self {
            Easing::Linear => t,
            Easing::Decelerate => decelerate(t),
            Easing::Accelerate => 1.0 - decelerate(1.0 - t),
        }
    }
}

/// A value between 0 and 1 on its way to a target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fade {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
    easing: Easing,
}

impl Fade {
    /// Resting at `value`.
    pub fn at(value: f32, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            start: now,
            duration: Duration::ZERO,
            easing: Easing::Linear,
        }
    }

    pub fn value(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return self.to;
        }
        let elapsed = now.saturating_duration_since(self.start).as_secs_f32();
        let t = (elapsed / self.duration.as_secs_f32()).min(1.0);
        self.from + (self.to - self.from) * self.easing.apply(t)
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    /// Still moving at `now`: another frame is needed.
    pub fn running(&self, now: Instant) -> bool {
        now < self.start + self.duration
    }

    /// Heads for `to` from wherever it is at `now`. `full` is the time for the whole range from
    /// 0 to 1, so a fade reversed halfway takes half as long; zero jumps there.
    pub fn go(&mut self, to: f32, full: Duration, easing: Easing, now: Instant) {
        if to == self.to {
            return;
        }
        let from = self.value(now);
        *self = Self {
            from,
            to,
            start: now,
            duration: full.mul_f32((to - from).abs()),
            easing,
        };
    }

    /// Fades to shown or to gone, as everything does that fades in its place; returns whether
    /// it was not on its way there already.
    pub fn show(&mut self, shown: bool, animate: bool, now: Instant) -> bool {
        let (to, full) = if shown { (1.0, ANSWER) } else { (0.0, RELEASE) };
        let turns = to != self.to;
        self.go(to, time(full, animate), Easing::Linear, now);
        turns
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn the_curves_are_those_of_the_guidance() {
        // The Bézier curve with the control points (x1, y1) and (x2, y2) at time `t`.
        let bezier = |(x1, y1): (f32, f32), (x2, y2): (f32, f32), t: f32| {
            let at = |p1: f32, p2: f32, s: f32| {
                let u = 1.0 - s;
                3.0 * u * u * s * p1 + 3.0 * u * s * s * p2 + s * s * s
            };
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..40 {
                let s = (low + high) / 2.0;
                if at(x1, x2, s) < t {
                    low = s;
                } else {
                    high = s;
                }
            }
            at(y1, y2, low)
        };
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            assert_eq!(Easing::Linear.apply(t), t);
            for (easing, p1, p2) in [
                (Easing::Decelerate, (0.0, 0.0), (0.0, 1.0)),
                (Easing::Accelerate, (1.0, 0.0), (1.0, 1.0)),
            ] {
                let (is, should) = (easing.apply(t), bezier(p1, p2, t));
                assert!(
                    (is - should).abs() < 1e-3,
                    "{easing:?} at {t}: {is} {should}"
                );
            }
        }
        // Most of the way is done early, or late.
        assert!(Easing::Decelerate.apply(0.25) > 0.65);
        assert!(Easing::Accelerate.apply(0.75) < 0.35);
    }

    #[test]
    fn what_fades_in_its_place_shows_quickly_and_goes_slower() {
        let t0 = Instant::now();
        let mut fade = Fade::at(0.0, t0);
        assert!(!fade.running(t0));
        assert!(fade.show(true, true, t0));
        assert!(!fade.show(true, true, t0 + MS), "on its way");
        assert!(fade.running(t0 + 82 * MS));
        assert!((fade.value(t0 + ANSWER / 2) - 0.5).abs() < 1e-4, "evenly");
        assert_eq!(fade.value(t0 + ANSWER), 1.0);
        assert!(!fade.running(t0 + ANSWER));

        let t1 = t0 + 400 * MS;
        assert!(fade.show(false, true, t1));
        assert!(fade.running(t1 + ANSWER));
        assert!((fade.value(t1 + RELEASE / 2) - 0.5).abs() < 1e-4);
        assert_eq!(fade.value(t1 + RELEASE), 0.0);

        fade.show(true, false, t1 + RELEASE);
        assert_eq!(fade.value(t1 + RELEASE), 1.0, "at once without animations");
    }

    #[test]
    fn reversing_halfway_takes_the_remaining_distance() {
        let t0 = Instant::now();
        let mut fade = Fade::at(0.0, t0);
        fade.go(1.0, 200 * MS, Easing::Decelerate, t0);
        let at = t0 + 100 * MS;
        let reached = fade.value(at);
        fade.go(0.0, 400 * MS, Easing::Accelerate, at);
        assert_eq!(fade.value(at), reached);
        assert!(fade.running(at + (400.0 * reached - 1.0) as u32 * MS));
        assert!(!fade.running(at + (400.0 * reached + 1.0) as u32 * MS));
        // Heading for the same target again changes nothing.
        let before = fade;
        fade.go(0.0, 400 * MS, Easing::Linear, at + 50 * MS);
        assert_eq!(fade, before);
    }

    #[test]
    fn a_docked_bar_slides_out_before_changing_edges() {
        use crate::config::model::Edge;
        let bottom = BarSettings::default();
        assert_eq!(bottom.edge, Edge::Bottom);
        let top = BarSettings {
            edge: Edge::Top,
            ..bottom.clone()
        };
        assert!(slides_out(&bottom, &top));
        assert!(!slides_out(&bottom, &bottom), "same edge");
        let floating = |s: &BarSettings| BarSettings {
            mode: BarMode::Floating,
            ..s.clone()
        };
        assert!(!slides_out(&floating(&bottom), &top), "was floating");
        assert!(!slides_out(&bottom, &floating(&top)), "becomes floating");
    }

    #[test]
    fn without_animations_it_jumps() {
        let t0 = Instant::now();
        let mut fade = Fade::at(0.0, t0);
        fade.go(1.0, Duration::ZERO, Easing::Decelerate, t0);
        assert_eq!(fade.value(t0), 1.0);
        assert!(!fade.running(t0));
        assert!(enabled(Animations::Auto, true));
        assert!(!enabled(Animations::Auto, false));
        assert!(enabled(Animations::On, false));
        assert!(!enabled(Animations::Off, true));
        assert_eq!(time(ANSWER, true), ANSWER);
        assert_eq!(time(ANSWER, false), Duration::ZERO);
    }
}
