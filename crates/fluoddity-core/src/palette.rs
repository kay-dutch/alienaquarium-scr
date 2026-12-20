//! Palettes: the colours a world's particles are drawn in, instead of the
//! HSV wheel.
//!
//! Upstream turns each particle's colour signal into a hue on the full
//! colour wheel, so every world is a rainbow in wheel order. A palette is a
//! few shades round the same circle, each over its own share of it; the
//! signal flows round it (`palette_color` in `camBrush.wgsl`), each stop
//! pure over the middle of its share and blending into the next over a
//! short edge, so a creature's gradients survive while the rainbow does not.
//! Drawn per world from a seed: each gets its own colours.
//!
//! Two kinds. [`Kind::Random`]: ten shades in a random order, evenly
//! spread. [`Kind::Animal`]: the colouring of an animal ([`FAMILIES`]): a
//! wide base, narrow accents and dim stops, uneven shares, so a body shows
//! stripes, spots and glowing tips rather than an even mix (an even mix of
//! many hues adds up to pastel under the additive glow).
//!
//! Random draws are mostly mid to full saturation: the sprites add up, and
//! pale shades stacked on each other wash toward white. Neighbouring
//! shades are kept apart in hue, so the blend between them never passes
//! through mud.

use crate::search::Rng;

/// The most stops a palette may have (the shader's array).
pub const MAX_STOPS: usize = 16;

/// Stops in a random palette.
pub const STOPS: usize = 10;
const _: () = assert!(STOPS <= MAX_STOPS);

/// How far a random palette's shades stray from its base hue, either way
/// (turns); its accents, from theirs.
pub const SHADE_SPREAD: f64 = 0.09;
const ACCENT_SPREAD: f64 = 0.04;

/// Half the width of the blend between two stops, as a share of the
/// narrower one: the middle 60 % of the narrowest stop is pure.
const EDGE_SHARE: f32 = 0.2;

/// The kinds of palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Ten related shades of one random hue (sometimes with an accent),
    /// evenly spread.
    Random,
    /// An animal's colouring, from [`FAMILIES`], varied per world.
    Animal,
}

/// One colour of a palette.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stop {
    /// RGB, 0..1, as the shader's HSV wheel gives them.
    pub color: [f32; 3],
    /// Where its share of the circle starts, in turns (0..1, ascending).
    pub at: f32,
}

/// A palette: stops round the hue circle, each up to the next one's start.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    /// What it was drawn from (an animal's name, or "random").
    pub name: &'static str,
    /// The stops, in order round the circle.
    pub stops: Vec<Stop>,
    /// Half the width of the blend at each boundary, in turns.
    pub edge: f32,
}

/// An animal's colouring: colours (`0xRRGGBB`) and their shares of the
/// circle, in order.
#[derive(Debug, Clone, Copy)]
pub struct Family {
    /// The animal.
    pub name: &'static str,
    /// Colour and share; the shares add up to 1.
    pub stops: &'static [(u32, f32)],
}

/// The animals. Dim stops (a fifth of the base's brightness or so) are the
/// stripes and shadows: on black a fully dark one would be a hole, and a
/// whole cohort landing on it would vanish.
pub const FAMILIES: &[Family] = &[
    Family {
        name: "tiger",
        stops: &[
            (0xff7a00, 0.40),
            (0x2a1000, 0.12),
            (0xffa020, 0.20),
            (0x2a1000, 0.12),
            (0xffe8c0, 0.16),
        ],
    },
    Family {
        name: "leopard",
        stops: &[
            (0xe8a030, 0.45),
            (0x301805, 0.12),
            (0xc06010, 0.18),
            (0x301805, 0.10),
            (0xfff0d0, 0.15),
        ],
    },
    Family {
        name: "coral snake",
        stops: &[
            (0xe01010, 0.34),
            (0x200808, 0.14),
            (0xffd020, 0.18),
            (0x200808, 0.14),
            (0xff3020, 0.20),
        ],
    },
    Family {
        name: "wasp",
        stops: &[
            (0xffd000, 0.38),
            (0x281e00, 0.16),
            (0xffb000, 0.30),
            (0x281e00, 0.16),
        ],
    },
    Family {
        name: "ladybird",
        stops: &[
            (0xe01818, 0.62),
            (0x200606, 0.18),
            (0xff5030, 0.14),
            (0xfff0e0, 0.06),
        ],
    },
    Family {
        name: "blue-ringed octopus",
        stops: &[
            (0xc89020, 0.50),
            (0x0a0c20, 0.10),
            (0x2060ff, 0.14),
            (0x0a0c20, 0.10),
            (0xe0b040, 0.16),
        ],
    },
    Family {
        name: "tree frog",
        stops: &[
            (0x30c030, 0.50),
            (0x0a2008, 0.12),
            (0x2040ff, 0.14),
            (0xff6000, 0.12),
            (0x80e040, 0.12),
        ],
    },
    Family {
        name: "gouldian finch",
        stops: &[
            (0x8020d0, 0.34),
            (0xffd020, 0.20),
            (0x20b040, 0.30),
            (0x40c0ff, 0.08),
            (0x100818, 0.08),
        ],
    },
    Family {
        name: "clownfish",
        stops: &[
            (0xff6a00, 0.46),
            (0x200a00, 0.07),
            (0xffffff, 0.20),
            (0x200a00, 0.07),
            (0xff8a20, 0.20),
        ],
    },
    Family {
        name: "mandarin fish",
        stops: &[
            (0x1060ff, 0.38),
            (0xff6010, 0.34),
            (0x0a1030, 0.10),
            (0xa0e020, 0.10),
            (0x20c0ff, 0.08),
        ],
    },
    Family {
        name: "poison frog",
        stops: &[
            (0x1040ff, 0.52),
            (0x060a20, 0.20),
            (0x40a0ff, 0.20),
            (0x060a20, 0.08),
        ],
    },
    Family {
        name: "nudibranch",
        stops: &[
            (0xd01830, 0.40),
            (0xffe040, 0.07),
            (0x7020c0, 0.40),
            (0xffe040, 0.07),
            (0x200830, 0.06),
        ],
    },
    Family {
        name: "peacock",
        stops: &[
            (0x00a0a0, 0.36),
            (0x1020a0, 0.28),
            (0xe0b030, 0.08),
            (0x20c040, 0.20),
            (0x081020, 0.08),
        ],
    },
    Family {
        name: "morpho",
        stops: &[
            (0x2080ff, 0.56),
            (0x081020, 0.22),
            (0x40e0ff, 0.14),
            (0xffffff, 0.08),
        ],
    },
    Family {
        name: "glow-worm",
        stops: &[
            (0x283010, 0.40),
            (0xc0ff40, 0.12),
            (0x183028, 0.36),
            (0xc0ff40, 0.12),
        ],
    },
    Family {
        name: "deep sea",
        stops: &[
            (0x1a2a80, 0.42),
            (0x40f0ff, 0.08),
            (0x501890, 0.42),
            (0x40f0ff, 0.08),
        ],
    },
];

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

/// RGB (0..1) to HSV (hue in turns).
fn to_hsv(c: [f32; 3]) -> (f64, f64, f64) {
    let (r, g, b) = (f64::from(c[0]), f64::from(c[1]), f64::from(c[2]));
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let d = mx - mn;
    let h = if d <= 0.0 {
        0.0
    } else if mx == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if mx == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, if mx > 0.0 { d / mx } else { 0.0 }, mx)
}

/// `0xRRGGBB` as RGB 0..1.
fn rgb(hex: u32) -> [f32; 3] {
    [hex >> 16, (hex >> 8) & 0xff, hex & 0xff].map(|c| c as f32 / 255.0)
}

/// The hue distance between two hues, in turns (0 to 0.5).
#[cfg(test)]
fn hue_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(1.0);
    d.min(1.0 - d)
}

/// WGSL's `smoothstep`.
fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Palette {
    /// A palette of `kind` from `seed`.
    pub fn draw(kind: Kind, seed: u64) -> Palette {
        match kind {
            Kind::Random => Palette::random(seed),
            Kind::Animal => Palette::animal(seed),
        }
    }

    /// Stops from colours and their shares (any positive numbers), the
    /// first starting at `offset` turns, with the blend edge from the
    /// narrowest share.
    fn from_shares(name: &'static str, colors: &[([f32; 3], f32)], offset: f32) -> Palette {
        let total: f32 = colors.iter().map(|c| c.1).sum();
        let mut at = 0.0;
        let mut stops: Vec<Stop> = colors
            .iter()
            .map(|&(color, share)| {
                let stop = Stop {
                    color,
                    at: (at + offset).rem_euclid(1.0),
                };
                at += share / total;
                stop
            })
            .collect();
        stops.sort_by(|a, b| a.at.total_cmp(&b.at));
        let narrowest = colors.iter().map(|c| c.1 / total).fold(1.0, f32::min);
        Palette {
            name,
            stops,
            edge: (EDGE_SHARE * narrowest).max(1e-3),
        }
    }

    /// A random palette of [`STOPS`] shades from `seed`: related shades
    /// within [`SHADE_SPREAD`] of one base hue, so a world has a colour of
    /// its own (ten hues anywhere made every body a rainbow: the owner,
    /// "Random calmer is my choice"); a third of them as they are, a third
    /// with a complementary accent (every fourth stop), a third with a
    /// split one (every fifth, a third of a turn either way). Most at
    /// saturation 0.55-1, some pale (0.35) or deep (brightness 0.5).
    pub fn random(seed: u64) -> Palette {
        let mut rng = Rng::new(seed ^ 0x9a1e_77e5);
        let base = rng.unit();
        let scheme = rng.below(3);
        let colors: Vec<([f32; 3], f32)> = (0..STOPS)
            .map(|i| {
                let centre = match scheme {
                    1 if i % 4 == 3 => Some(base + 0.5),
                    2 if i % 5 == 4 => Some(base + if i % 2 == 0 { 1.0 / 3.0 } else { -1.0 / 3.0 }),
                    _ => None,
                };
                let (centre, spread) = match centre {
                    Some(c) => (c, ACCENT_SPREAD),
                    None => (base, SHADE_SPREAD),
                };
                let h = (centre + spread * (2.0 * rng.unit() - 1.0)).rem_euclid(1.0);
                let kind = rng.unit();
                let (s, v) = if kind < 0.7 {
                    (0.55 + 0.45 * rng.unit(), 0.75 + 0.25 * rng.unit())
                } else if kind < 0.85 {
                    (0.35, 0.9 + 0.1 * rng.unit())
                } else {
                    (0.7 + 0.3 * rng.unit(), 0.5)
                };
                (hsv(h, s, v), 1.0)
            })
            .collect();
        Palette::from_shares("random", &colors, 0.0)
    }

    /// An animal's colouring from `seed`: a family from [`FAMILIES`], its
    /// pattern two to four times round the circle (as many as fit: a
    /// body's signal spans little of the circle, and only narrow stops let
    /// it cross into the stripes and spots), turned by a random offset,
    /// each colour's hue moved up to 0.025 turn and its brightness up to
    /// 12 %, each share up to 25 %.
    pub fn animal(seed: u64) -> Palette {
        let mut rng = Rng::new(seed ^ 0x5eed_a41a);
        let family = FAMILIES[rng.below(FAMILIES.len())];
        let most = (MAX_STOPS / family.stops.len()).min(4);
        let repeats = 2 + rng.below(most - 1);
        let mut colors = Vec::with_capacity(family.stops.len() * repeats);
        for _ in 0..repeats {
            for &(hex, share) in family.stops {
                let (h, s, v) = to_hsv(rgb(hex));
                let h = h + 0.05 * (rng.unit() - 0.5);
                let v = (v * (1.0 + 0.24 * (rng.unit() - 0.5))).min(1.0);
                let share = share * (1.0 + 0.5 * (rng.unit() - 0.5)) as f32;
                colors.push((hsv(h, s, v), share));
            }
        }
        Palette::from_shares(family.name, &colors, rng.unit() as f32)
    }

    /// The colour at `hue` (turns), as `palette_color` in `camBrush.wgsl`
    /// computes it: the stop whose share holds it, blended into its
    /// neighbours within `edge` of either boundary.
    pub fn color(&self, hue: f32) -> [f32; 3] {
        let n = self.stops.len();
        let x = hue.rem_euclid(1.0);
        let i = self.stops.iter().rposition(|s| s.at <= x).unwrap_or(n - 1);
        let (prev, next) = ((i + n - 1) % n, (i + 1) % n);
        let start = self.stops[i].at;
        let mut end = self.stops[next].at;
        let y = if x < start { x + 1.0 } else { x };
        if end <= start {
            end += 1.0;
        }
        let e = self.edge;
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
            std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
        };
        let c = mix(
            self.stops[prev].color,
            self.stops[i].color,
            smoothstep(start - e, start + e, y),
        );
        mix(c, self.stops[next].color, smoothstep(end - e, end + e, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
    }

    #[test]
    fn random_palettes_are_seeded_and_constrained() {
        let a = Palette::random(7);
        assert_eq!(a, Palette::random(7));
        assert_ne!(a, Palette::random(8));
        for seed in 0..200 {
            let p = Palette::random(seed);
            assert_eq!(p.stops.len(), STOPS);
            for (i, s) in p.stops.iter().enumerate() {
                let c = s.color;
                assert!(c.iter().all(|x| (0.0..=1.0).contains(x)), "{seed}: {c:?}");
                // Coloured: never grey (saturation at least 0.35).
                assert!(to_hsv(c).1 >= 0.35 - 1e-4, "{seed}: {c:?}");
                // Evenly spread.
                assert!((s.at - i as f32 / STOPS as f32).abs() < 1e-5);
            }
            // Related shades: at least seven stops within the spread of
            // one of them (the base's family; accents are the rest).
            let hues: Vec<f64> = p.stops.iter().map(|s| to_hsv(s.color).0).collect();
            let family = hues
                .iter()
                .map(|&h| {
                    hues.iter()
                        .filter(|&&o| hue_distance(h, o) <= 2.0 * SHADE_SPREAD + 1e-3)
                        .count()
                })
                .max()
                .unwrap_or(0);
            assert!(family >= 7, "{seed}: {hues:?}");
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
                    .map(|s| to_hsv(s.color).0)
                    .collect();
                hues.windows(2).all(|w| (w[1] - w[0]).rem_euclid(1.0) < 0.5)
            })
            .count();
        assert!(ordered < 5, "{ordered} of 50 walk the wheel one way");
    }

    #[test]
    fn families_are_well_formed() {
        for f in FAMILIES {
            let total: f32 = f.stops.iter().map(|s| s.1).sum();
            assert!(
                (total - 1.0).abs() < 1e-4,
                "{}: shares add to {total}",
                f.name
            );
            // Two repeats fit the shader's array.
            assert!(f.stops.len() * 2 <= MAX_STOPS, "{}", f.name);
            // Contrast: brightness at least a third apart, or white spots.
            let v: Vec<f64> = f.stops.iter().map(|s| to_hsv(rgb(s.0)).2).collect();
            let mx = v.iter().copied().fold(0.0, f64::max);
            let mn = v.iter().copied().fold(1.0, f64::min);
            assert!(
                mx - mn >= 0.33 || f.stops.iter().any(|s| s.0 == 0xffffff),
                "{}",
                f.name
            );
        }
    }

    #[test]
    fn animal_palettes_are_seeded_and_cover_the_families() {
        let mut names = std::collections::HashSet::new();
        for seed in 0..300 {
            let p = Palette::animal(seed);
            assert_eq!(p, Palette::animal(seed));
            names.insert(p.name);
            assert!(p.stops.len() <= MAX_STOPS);
            assert!(p.stops.windows(2).all(|w| w[0].at < w[1].at), "{seed}");
            assert!(p.stops.iter().all(|s| (0.0..1.0).contains(&s.at)));
            assert!(p.edge > 0.0 && p.edge < 0.05, "{seed}: {}", p.edge);
            for s in &p.stops {
                assert!(s.color.iter().all(|x| (0.0..=1.0).contains(x)));
            }
        }
        assert_eq!(names.len(), FAMILIES.len(), "every family is drawn");
    }

    /// The middle of a stop's share is its colour; the colour is continuous
    /// round the circle, wrap included.
    #[test]
    fn colors_hold_in_the_middle_and_blend_at_the_edges() {
        for seed in 0..50 {
            for p in [Palette::random(seed), Palette::animal(seed)] {
                let n = p.stops.len();
                for i in 0..n {
                    let start = p.stops[i].at;
                    let mut end = p.stops[(i + 1) % n].at;
                    if end <= start {
                        end += 1.0;
                    }
                    let mid = ((start + end) / 2.0).rem_euclid(1.0);
                    assert!(close(p.color(mid), p.stops[i].color), "{seed} {i}");
                }
                let steps = 4000;
                for k in 0..steps {
                    let a = p.color(k as f32 / steps as f32);
                    let b = p.color((k + 1) as f32 / steps as f32);
                    let jump = a
                        .iter()
                        .zip(b)
                        .map(|(x, y)| (x - y).abs())
                        .fold(0.0, f32::max);
                    assert!(jump < 0.2, "{seed} {}: jump {jump} at {k}", p.name);
                }
            }
        }
    }
}
