//! Palettes: the colours a world's particles are drawn in, instead of the
//! HSV wheel.
//!
//! Upstream turns each particle's colour signal into a hue on the full
//! colour wheel, so every world is a rainbow in wheel order. A palette is a
//! handful of shades in a random order, varied in hue, saturation and
//! brightness; the signal flows smoothly round it (`palette_color` in
//! `camBrush.wgsl`), so a creature's gradients survive while the rainbow's
//! order does not. Drawn per world from a seed: each gets its own colours.
//!
//! The draws are mostly mid to full saturation: the sprites add up, and pale
//! shades stacked on each other wash toward white (seen in the mock-ups).
//! Neighbouring shades are kept apart in hue, so the blend between them
//! never passes through mud.

use crate::search::Rng;

/// The most stops a palette may have (the shader's array).
pub const MAX_STOPS: usize = 16;

/// Stops in a random palette.
pub const STOPS: usize = 10;
const _: () = assert!(STOPS <= MAX_STOPS);

/// Smallest hue difference between neighbouring stops (in turns).
pub const MIN_HUE_STEP: f64 = 0.12;

/// A palette: colour stops evenly spaced round the hue circle, linear RGB
/// 0..1.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    /// The stops, in order round the circle.
    pub stops: Vec<[f32; 3]>,
}

/// HSV (all 0..1, hue in turns) to RGB.
fn hsv(h: f64, s: f64, v: f64) -> [f32; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let i = h.floor();
    let f = h - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match i as u32 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [r as f32, g as f32, b as f32]
}

/// The hue distance between two hues, in turns (0 to 0.5).
fn hue_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(1.0);
    d.min(1.0 - d)
}

impl Palette {
    /// A random palette of [`STOPS`] shades from `seed`: hues anywhere,
    /// each at least [`MIN_HUE_STEP`] from the one before (and the last
    /// from the first); four in five at saturation 0.6-1, the rest pale
    /// (0.35) or deep (brightness 0.55).
    pub fn random(seed: u64) -> Palette {
        let mut rng = Rng::new(seed ^ 0x9a1e_77e5);
        let mut hues: Vec<f64> = Vec::with_capacity(STOPS);
        while hues.len() < STOPS {
            let h = rng.unit();
            let after = hues
                .last()
                .is_none_or(|&p| hue_distance(h, p) >= MIN_HUE_STEP);
            let closes = hues.len() + 1 < STOPS || hue_distance(h, hues[0]) >= MIN_HUE_STEP;
            if after && closes {
                hues.push(h);
            }
        }
        let stops = hues
            .into_iter()
            .map(|h| {
                let kind = rng.unit();
                let (s, v) = if kind < 0.8 {
                    (0.6 + 0.4 * rng.unit(), 0.8 + 0.2 * rng.unit())
                } else if kind < 0.9 {
                    (0.35, 0.9 + 0.1 * rng.unit())
                } else {
                    (0.7 + 0.3 * rng.unit(), 0.55)
                };
                hsv(h, s, v)
            })
            .collect();
        Palette { stops }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hue_of(c: [f32; 3]) -> f64 {
        let (r, g, b) = (f64::from(c[0]), f64::from(c[1]), f64::from(c[2]));
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        let d = mx - mn;
        let h = if mx == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if mx == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        h / 6.0
    }

    #[test]
    fn random_palettes_are_seeded_and_constrained() {
        let a = Palette::random(7);
        assert_eq!(a, Palette::random(7));
        assert_ne!(a, Palette::random(8));
        for seed in 0..200 {
            let p = Palette::random(seed);
            assert_eq!(p.stops.len(), STOPS);

            for (i, c) in p.stops.iter().enumerate() {
                assert!(c.iter().all(|x| (0.0..=1.0).contains(x)), "{seed}: {c:?}");
                // Coloured: never grey (saturation at least 0.35).
                let (mx, mn) = (
                    c.iter().copied().fold(0.0, f32::max),
                    c.iter().copied().fold(1.0, f32::min),
                );
                assert!(mx - mn >= 0.35 * mx - 1e-4, "{seed}: {c:?}");
                // Apart from the next one, round the circle.
                let next = p.stops[(i + 1) % STOPS];
                assert!(
                    hue_distance(hue_of(*c), hue_of(next)) >= MIN_HUE_STEP - 1e-3,
                    "{seed}: {c:?} {next:?}"
                );
            }
        }
    }

    /// Not a rainbow: the stops do not walk the wheel in order.
    #[test]
    fn not_in_wheel_order() {
        let ordered = (0..50)
            .filter(|&seed| {
                let hues: Vec<f64> = Palette::random(seed)
                    .stops
                    .iter()
                    .map(|c| hue_of(*c))
                    .collect();
                hues.windows(2).all(|w| (w[1] - w[0]).rem_euclid(1.0) < 0.5)
            })
            .count();
        assert!(ordered < 5, "{ordered} of 50 walk the wheel one way");
    }
}
