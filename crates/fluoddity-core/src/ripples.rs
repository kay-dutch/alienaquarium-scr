//! Ours: rings on the water between worlds (`ripples.wgsl` draws them).
//! Where the drops fall on the desk, when, and how fast their rings spread:
//! fast enough that they have washed every screen before the water calms,
//! so the new world is left as it is.

use crate::desk::Desk;
use crate::search::Rng;

/// How long the rings take, in seconds, from the first drop to still water.
pub const SECONDS: f64 = 2.0;

/// The leading rings' wavelength, as a share of the screens' mean height
/// (at 0.025 the crests moved most of a wavelength a frame: they strobed).
pub const WAVELENGTH: f64 = 0.05;

/// A drop's train, in leading wavelengths.
pub const RINGS: f64 = 7.0;

/// How far into a train (0 its leading ring, 1 its last) the new world has
/// fully come in: `ripples.wgsl`'s `smoothstep(0.15, 0.45, behind)`.
pub const WASHED: f64 = 0.45;

/// By this share of [`SECONDS`] every point has been washed (the old world
/// fading to black meanwhile); the water calms over the rest (the owner:
/// "2s total, also the previous world can in mean time fade to black").
pub const COVERED: f64 = 0.55;

/// The most drops (`ripples.wgsl`'s array).
pub const MAX_DROPS: usize = 8;

/// One drop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drop {
    /// Where it falls, in desk points (y down).
    pub centre: [f64; 2],
    /// When, in seconds from the transition's start.
    pub start: f64,
    /// Its rings' strength, 0..1.
    pub strength: f64,
}

/// The drops of one transition.
#[derive(Debug, Clone, PartialEq)]
pub struct Rain {
    /// The drops, the first at the start.
    pub drops: Vec<Drop>,
    /// How fast the rings spread, desk points a second.
    pub speed: f64,
    /// The leading rings' wavelength, desk points.
    pub wavelength: f64,
}

impl Rain {
    /// Drops on `desk`, two per screen and one more (at most
    /// [`MAX_DROPS`]), each on a screen chosen by its area, away from its
    /// edges, the farthest of a few candidates from the drops before it
    /// (spread drops let the rings spread slower); the first at once, the
    /// others soon after. The speed is the least that washes every screen
    /// by [`COVERED`].
    pub fn new(desk: &Desk, rng: &mut Rng) -> Rain {
        let screens = &desk.screens;
        let mean_height = screens.iter().map(|s| s.h).sum::<f64>() / screens.len().max(1) as f64;
        let wavelength = WAVELENGTH * mean_height;
        let count = (2 * screens.len() + 1).min(MAX_DROPS);
        let total: f64 = screens.iter().map(|s| s.w * s.h).sum();
        let spot = |rng: &mut Rng| {
            let mut pick = rng.unit() * total;
            let screen = screens
                .iter()
                .find(|s| {
                    pick -= s.w * s.h;
                    pick <= 0.0
                })
                .unwrap_or(&screens[screens.len() - 1]);
            [
                screen.x + screen.w * (0.1 + 0.8 * rng.unit()),
                screen.y + screen.h * (0.1 + 0.8 * rng.unit()),
            ]
        };
        let mut drops: Vec<Drop> = Vec::with_capacity(count);
        for i in 0..count {
            let nearest = |c: [f64; 2], drops: &[Drop]| {
                drops
                    .iter()
                    .map(|d| distance(c, d.centre))
                    .fold(f64::INFINITY, f64::min)
            };
            let centre = (0..CANDIDATES)
                .map(|_| spot(rng))
                .max_by(|a, b| nearest(*a, &drops).total_cmp(&nearest(*b, &drops)))
                .unwrap_or_else(|| spot(rng));
            let start = if i == 0 {
                0.0
            } else {
                SECONDS * (0.04 + 0.08 * rng.unit())
            };
            drops.push(Drop {
                centre,
                start,
                strength: 0.7 + 0.3 * rng.unit(),
            });
        }
        drops.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut rain = Rain {
            drops,
            speed: 0.0,
            wavelength,
        };
        // A point between samples is at most half a cell's diagonal from
        // one, so at most that much farther from any drop.
        let slack = screens
            .iter()
            .map(|s| s.w.hypot(s.h) / (2.0 * SAMPLES as f64))
            .fold(0.0, f64::max);
        rain.speed = samples(desk)
            .map(|p| rain.speed_to_wash(p, slack))
            .fold(0.0, f64::max);
        rain
    }

    /// A train's length, from its leading ring to its last, desk points.
    pub fn train(&self) -> f64 {
        RINGS * self.wavelength
    }

    /// `drop`'s leading ring's radius `elapsed` seconds into the
    /// transition (0 before it falls).
    pub fn radius(&self, drop: &Drop, elapsed: f64) -> f64 {
        (self.speed * (elapsed - drop.start)).max(0.0)
    }

    /// The water's calm `elapsed` seconds in: 0 moving, 1 still (from
    /// [`COVERED`] to the end, eased).
    pub fn calm(elapsed: f64) -> f64 {
        let t = ((elapsed / SECONDS - COVERED) / (1.0 - COVERED)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// The old world's brightness `elapsed` seconds in: 1 at the start, 0
    /// by the time every point is washed (eased).
    pub fn fading(elapsed: f64) -> f64 {
        let t = (elapsed / (COVERED * SECONDS)).clamp(0.0, 1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    }

    /// Whether `p` (desk points) is washed `elapsed` seconds in: some
    /// drop's train has passed it by [`WASHED`].
    pub fn washed(&self, p: [f64; 2], elapsed: f64) -> bool {
        self.drops.iter().any(|d| {
            let r = self.radius(d, elapsed);
            r > 0.0 && r - distance(p, d.centre) >= WASHED * self.train()
        })
    }

    /// The least speed at which some drop washes `p`, and everything
    /// within `slack` of it, by [`COVERED`].
    fn speed_to_wash(&self, p: [f64; 2], slack: f64) -> f64 {
        let by = COVERED * SECONDS;
        self.drops
            .iter()
            .filter(|d| d.start < by)
            .map(|d| (distance(p, d.centre) + slack + WASHED * self.train()) / (by - d.start))
            .fold(f64::INFINITY, f64::min)
    }
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Candidate spots for each drop (the farthest from the drops before it
/// wins).
const CANDIDATES: usize = 8;

/// The sample grid's cells along each side of a screen.
const SAMPLES: usize = 32;

/// Points over every screen on a grid of [`SAMPLES`] cells a side, its
/// corners and edges among them: where the speed is chosen.
fn samples(desk: &Desk) -> impl Iterator<Item = [f64; 2]> + '_ {
    const N: usize = SAMPLES;
    desk.screens.iter().flat_map(|s| {
        (0..=N).flat_map(move |i| {
            (0..=N).map(move |j| {
                [
                    s.x + s.w * i as f64 / N as f64,
                    s.y + s.h * j as f64 / N as f64,
                ]
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::Rect;

    fn desks() -> Vec<Desk> {
        vec![
            Desk::new(vec![Rect::new(0.0, 0.0, 1512.0, 982.0)], 2.0),
            Desk::new(vec![Rect::new(0.0, 0.0, 3840.0, 2160.0)], 2.0),
            Desk::new(
                vec![
                    Rect::new(0.0, 0.0, 2560.0, 1440.0),
                    Rect::new(2560.0, 0.0, 2560.0, 1440.0),
                    Rect::new(1700.0, 1440.0, 1512.0, 982.0),
                ],
                2.0,
            ),
        ]
    }

    /// Every point of every screen washed by the time the water calms, on
    /// a finer grid than the one the speed was chosen on.
    #[test]
    fn the_rings_wash_every_screen() {
        for desk in desks() {
            for seed in 0..40 {
                let rain = Rain::new(&desk, &mut Rng::new(seed));
                let at = COVERED * SECONDS;
                for s in &desk.screens {
                    for i in 0..=97 {
                        for j in 0..=61 {
                            let p = [
                                s.x + s.w * f64::from(i) / 97.0,
                                s.y + s.h * f64::from(j) / 61.0,
                            ];
                            assert!(rain.washed(p, at + 1e-9), "{p:?} seed {seed}");
                        }
                    }
                }
                assert!(Rain::calm(at) == 0.0 && Rain::calm(SECONDS) == 1.0);
                assert!(Rain::fading(0.0) == 1.0 && Rain::fading(at) == 0.0);
            }
        }
    }

    #[test]
    fn drops_fall_on_screens_early() {
        for desk in desks() {
            let rain = Rain::new(&desk, &mut Rng::new(3));
            assert_eq!(
                rain.drops.len(),
                (2 * desk.screens.len() + 1).min(MAX_DROPS)
            );
            assert_eq!(rain.drops[0].start, 0.0);
            for d in &rain.drops {
                assert!(d.start <= SECONDS * 0.12);
                assert!(desk.screens.iter().any(|s| {
                    (s.x..=s.x + s.w).contains(&d.centre[0])
                        && (s.y..=s.y + s.h).contains(&d.centre[1])
                }));
            }
            // The same drops from the same seed.
            assert_eq!(rain, Rain::new(&desk, &mut Rng::new(3)));
            // Spreading at a pace a screen can follow: not more than
            // three screen heights a second.
            let tallest = desk.screens.iter().map(|s| s.h).fold(0.0, f64::max);
            assert!(rain.speed < 3.0 * tallest, "{}", rain.speed);
        }
    }
}
