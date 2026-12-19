//! How often to draw (after Matrix Dreams' `pace`, the author's own, MIT).
//! A screen saver first: light on the machine comes before smoothness.
//! The frame rate setting is 15, 30 or 60, or [`AUTO`]: 60 while the machine
//! can spare it, 30 when it is on battery, in a power-saving mode, hot or
//! busy (asked by `fluoddity_gpu::machine`). The particles move
//! continuously, so Auto is smoother whenever it is 60; the simulation's
//! speed is per second, so the rate changes only how often it is drawn.
//!
//! Frames last a whole number of display refreshes, so each stays on screen
//! equally long (30 fps on a 144 Hz display is 28.8 a second: five
//! refreshes a frame), and the show's clock is snapped to that grid, so
//! motion advances in equal steps however the timer wakes.

/// The frame rate setting's Auto.
pub const AUTO: u32 = 0;
/// Frames a second of Auto when the machine is constrained.
pub const LIGHT_FPS: u32 = 30;
/// Frames a second of Auto when it is not.
pub const SMOOTH_FPS: u32 = 60;

/// Frames a second to aim for with the setting `fps` ([`AUTO`] or a rate),
/// the machine `constrained` or not.
pub fn target_fps(fps: u32, constrained: bool) -> u32 {
    match fps {
        AUTO if constrained => LIGHT_FPS,
        AUTO => SMOOTH_FPS,
        fps => fps,
    }
}

/// The frame rate the simulation's clock is counted in for the setting
/// `fps`: Auto's smooth rate (evolution's generations are counted in
/// frames at this rate).
pub fn nominal_fps(fps: u32) -> u32 {
    if fps == AUTO { SMOOTH_FPS } else { fps }
}

/// A display's refresh rate as reported, made exact: Windows reports whole
/// numbers and rounds the video rates down (59.94 Hz as 59), and a timer
/// 1.6 % slow beside the display would show one frame twice every couple
/// of seconds. A whole rate one short of a common one is taken as its
/// 1000/1001 rate.
pub fn exact_refresh(hz: f64) -> f64 {
    const COMMON: [f64; 8] = [24.0, 30.0, 48.0, 60.0, 72.0, 120.0, 144.0, 240.0];
    if hz.fract() == 0.0 && COMMON.contains(&(hz + 1.0)) {
        (hz + 1.0) * 1000.0 / 1001.0
    } else {
        hz
    }
}

/// Display refreshes per frame for `fps` on a display refreshing `refresh`
/// times a second: a whole number, at least 1, so every frame stays on
/// screen equally long. An unknown rate (0) counts as 60 Hz.
pub fn refreshes_per_frame(refresh: f64, fps: u32) -> u32 {
    let refresh = if refresh.is_finite() && refresh > 1.0 {
        refresh
    } else {
        60.0
    };
    ((refresh / f64::from(fps.max(1))).round() as u32).max(1)
}

/// Seconds a frame for `fps` on a display refreshing `refresh` times a
/// second (whole refreshes; an unknown rate counts as 60 Hz).
pub fn frame_period(refresh: f64, fps: u32) -> f64 {
    let refresh = if refresh.is_finite() && refresh > 1.0 {
        refresh
    } else {
        60.0
    };
    f64::from(refreshes_per_frame(refresh, fps)) / refresh
}

/// `elapsed` seconds snapped to the grid of `period` (one frame), at least
/// one period: motion advances in equal steps whatever the timer's jitter.
pub fn snap(elapsed: f64, period: f64) -> f64 {
    if period > 0.0 {
        (elapsed / period).round().max(1.0) * period
    } else {
        elapsed
    }
}

/// Physics sub-steps for a frame of `dt` seconds at `steps_per_second`,
/// carrying the fraction left over in `carry` (so speed is per second at
/// any frame rate). At least one, at most `max`.
pub fn steps_for(dt: f64, steps_per_second: f64, carry: &mut f64, max: u32) -> u32 {
    let want = dt.max(0.0) * steps_per_second + *carry;
    let steps = (want.round().max(0.0) as u32).clamp(1, max.max(1));
    *carry = (want - f64::from(steps)).clamp(-1.0, 1.0);
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_is_smooth_unless_constrained() {
        assert_eq!(target_fps(AUTO, false), 60);
        assert_eq!(target_fps(AUTO, true), 30);
        assert_eq!(target_fps(15, false), 15);
        assert_eq!(target_fps(60, true), 60);
        assert_eq!(nominal_fps(AUTO), 60);
        assert_eq!(nominal_fps(30), 30);
    }

    #[test]
    fn rounded_down_video_rates_are_made_exact() {
        assert!((exact_refresh(59.0) - 59.94).abs() < 0.001);
        assert!((exact_refresh(119.0) - 119.88).abs() < 0.001);
        assert_eq!(exact_refresh(60.0), 60.0);
        assert_eq!(exact_refresh(75.0), 75.0);
    }

    #[test]
    fn whole_refreshes_per_frame() {
        assert_eq!(refreshes_per_frame(60.0, 30), 2);
        assert_eq!(refreshes_per_frame(60.0, 60), 1);
        assert_eq!(refreshes_per_frame(144.0, 30), 5);
        assert_eq!(refreshes_per_frame(144.0, 60), 2);
        assert_eq!(refreshes_per_frame(165.0, 60), 3);
        assert_eq!(refreshes_per_frame(30.0, 60), 1);
        assert_eq!(refreshes_per_frame(0.0, 30), 2);
        assert!((frame_period(144.0, 30) - 5.0 / 144.0).abs() < 1e-12);
    }

    #[test]
    fn snapping_keeps_equal_steps() {
        let p = 1.0 / 30.0;
        assert!((snap(0.0341, p) - p).abs() < 1e-12);
        assert!((snap(0.0612, p) - 2.0 * p).abs() < 1e-12);
        assert!((snap(0.001, p) - p).abs() < 1e-12);
        assert_eq!(snap(0.5, 0.0), 0.5);
    }

    #[test]
    fn steps_follow_the_clock_at_any_rate() {
        // 300 steps a second: 10 a frame at 30 fps, 5 at 60, over a second.
        for (fps, each) in [(30, 10), (60, 5)] {
            let mut carry = 0.0;
            let total: u32 = (0..fps)
                .map(|_| steps_for(1.0 / f64::from(fps), 300.0, &mut carry, 40))
                .sum();
            assert_eq!(total, 300);
            assert_eq!(steps_for(1.0 / f64::from(fps), 300.0, &mut 0.0, 40), each);
        }
        // A fraction carries: 75 a second at 60 fps is 1.25 a frame.
        let mut carry = 0.0;
        let total: u32 = (0..60)
            .map(|_| steps_for(1.0 / 60.0, 75.0, &mut carry, 40))
            .sum();
        assert_eq!(total, 75);
        // A stall is capped.
        assert_eq!(steps_for(2.0, 300.0, &mut 0.0, 40), 40);
    }
}
