//! Framing: where the eye lands. The thirds of a picture (the crossings of
//! the lines a third of the way across and down) draw attention, and a
//! line rising from bottom left to top right reads as bright where one
//! falling from top left to bottom right reads as sombre. So the world is
//! shown shifted, slowly, to put its most striking bodies on the thirds.
//!
//! Only a world that wraps can be shifted: a torus has no edge, so moving
//! the picture changes where things sit and nothing else (the shift is a
//! display matter; the physics never sees it). Every screen has its own
//! thirds, from its own shape; the shift is one for the whole desk, so it
//! aims at the nearest of all of them.
//!
//! The bodies come from the particles' density (`metrics::segment`); a
//! body weighs its mass, more with knots in it (nuclei, organelles: the
//! detail the eye goes to).

use crate::desk::Desk;
use crate::metrics::{Density, Segmentation};

/// Which thirds the framing prefers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    /// Bottom left and top right: the rising diagonal, bright.
    Rising,
    /// Top left and bottom right: the falling diagonal, sombre.
    Falling,
    /// All four alike.
    Even,
}

/// A point the eye goes to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// Where, in world units (y up).
    pub at: [f64; 2],
}

/// A body to frame: its centre in world units and its weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Focus {
    /// Where, in world units (y up).
    pub at: [f64; 2],
    /// Mass, more with knots.
    pub weight: f64,
}

/// Bodies handed to the framing: the heaviest few (it frames one and
/// keeps the others for when that one goes).
pub const FOCUSES: usize = 3;

/// A body stays the one framed while it weighs at least this share of the
/// heaviest...
const KEEP: f64 = 0.5;

/// ...and is found again within this of where it was (world units; a few
/// seconds of swimming).
const FOLLOW: f64 = 0.4;

/// The framing moves only when its body is further than this from its
/// point (world units): a body that wobbles in place leaves it be.
const SETTLED: f64 = 0.06;

/// The easing's time constant, in seconds: most of a move in a minute.
const EASE_SECONDS: f64 = 20.0;

/// The fastest the picture moves, in world units per second (the world is
/// about 2.7 wide at 16:9): slow enough to read as drift, not a pan.
const MAX_SPEED: f64 = 0.03;

/// The thirds of every screen of `desk` that `mood` uses, as world
/// points: a rising mood the bottom left and top right of each screen, a
/// falling one the top left and bottom right, an even one all four. (A
/// milder preference, the other diagonal at a fifth of the pull, still let
/// a young body near the wrong third settle there for good.)
pub fn points(desk: &Desk, mood: Mood) -> Vec<Point> {
    let mut points = Vec::with_capacity(desk.screens.len() * 4);
    for &r in &desk.screens {
        let (c, h) = desk.world_rect(r);
        // y up: (-1, -1) is bottom left.
        for (sx, sy) in [(-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (1.0, -1.0)] {
            let rising = sx == sy;
            let used = match mood {
                Mood::Rising => rising,
                Mood::Falling => !rising,
                Mood::Even => true,
            };
            if used {
                points.push(Point {
                    at: [c[0] + sx * h[0] / 3.0, c[1] + sy * h[1] / 3.0],
                });
            }
        }
    }
    points
}

/// The heaviest `n` bodies of `segments` (on a `grid` of cells over the
/// world spanning ±`half`; centroids in cells, a cell's centre at +0.5),
/// as focuses: weight = mass × (1 + knots / 4),
/// knots counted up to 8.
pub fn focuses(segments: &Segmentation, grid: [usize; 2], half: [f64; 2], n: usize) -> Vec<Focus> {
    let mut focuses: Vec<Focus> = segments
        .bodies
        .iter()
        .map(|b| Focus {
            at: [
                (f64::from(b.centroid[0]) / grid[0] as f64 * 2.0 - 1.0) * half[0],
                (f64::from(b.centroid[1]) / grid[1] as f64 * 2.0 - 1.0) * half[1],
            ],
            weight: f64::from(b.mass) * (1.0 + f64::from(b.nuclei.min(8)) / 4.0),
        })
        .collect();
    focuses.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    focuses.truncate(n);
    focuses
}

/// The heaviest bodies of a count of `entities` particles (`d`, over the
/// world spanning ±`half`; `wrap` joins the edges), as [`FOCUSES`]
/// focuses. The bodies are the survey's: cells at 3 times the mean
/// density, grown through cells at 1.5 times, 40 particles at least.
pub fn focuses_of(d: &Density, entities: u32, half: [f64; 2], wrap: bool) -> Vec<Focus> {
    let mean = f64::from(entities) / (d.width * d.height).max(1) as f64;
    let enter = (3.0 * mean).ceil() as u32;
    let stay = (1.5 * mean).ceil() as u32;
    let segments = crate::metrics::segment(d, enter, stay, 40, wrap);
    focuses(&segments, [d.width, d.height], half, FOCUSES)
}

/// `d` wrapped into [-half, half) on each axis: the shortest way round.
pub fn wrap(d: [f64; 2], half: [f64; 2]) -> [f64; 2] {
    std::array::from_fn(|k| {
        let size = 2.0 * half[k];
        d[k] - size * ((d[k] + half[k]) / size).floor()
    })
}

/// The squared distance round the torus between `a` and `b`.
fn distance2(a: [f64; 2], b: [f64; 2], half: [f64; 2]) -> f64 {
    let d = wrap([a[0] - b[0], a[1] - b[1]], half);
    d[0] * d[0] + d[1] * d[1]
}

/// What a count did to the framing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aim {
    /// No bodies: nothing changed.
    Nothing,
    /// The framed body is where it should be.
    Kept,
    /// The framed body moved, and the target with it.
    Followed,
    /// Another body was picked.
    Picked,
}

/// The body being framed: where it was last seen (world units, unshifted)
/// and the point it is put on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Anchor {
    at: [f64; 2],
    point: usize,
}

/// The framing over time: one body followed and put on one point, the
/// shift easing there.
///
/// One body, not a compromise between several: bodies merge, split and
/// trade places in weight, and a framing that re-weighed them all at every
/// count wandered and never arrived (seen on FlowerJellies). So the
/// heaviest body is picked and followed from count to count; another is
/// picked only when it is gone or has grown light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Framer {
    /// The shift shown, world units, within ±half.
    pub shift: [f64; 2],
    /// Where it is going.
    pub target: [f64; 2],
    /// The world's half extent.
    pub half: [f64; 2],
    anchor: Option<Anchor>,
}

impl Framer {
    /// No shift, in a world spanning ±`half`.
    pub fn new(half: [f64; 2]) -> Framer {
        Framer {
            shift: [0.0; 2],
            target: [0.0; 2],
            half,
            anchor: None,
        }
    }

    /// Aim from a new count's `focuses` (heaviest first): follow the body
    /// framed so far if it is still there and still heavy; otherwise
    /// frame the heaviest, on the point it shows nearest to now. The target
    /// moves only when the body is off its point by more than [`SETTLED`].
    pub fn aim(&mut self, focuses: &[Focus], points: &[Point]) -> Aim {
        let (Some(heaviest), false) = (focuses.first(), points.is_empty()) else {
            return Aim::Nothing;
        };
        let half = self.half;
        let followed = self.anchor.and_then(|a| {
            focuses
                .iter()
                .filter(|f| f.weight >= KEEP * heaviest.weight)
                .map(|f| (distance2(f.at, a.at, half), f))
                .filter(|(d, _)| *d <= FOLLOW * FOLLOW)
                .min_by(|x, y| x.0.total_cmp(&y.0))
                .map(|(_, f)| Anchor {
                    at: f.at,
                    point: a.point,
                })
        });
        let anchor = followed.unwrap_or_else(|| {
            let shown = [
                heaviest.at[0] + self.shift[0],
                heaviest.at[1] + self.shift[1],
            ];
            let point = (0..points.len())
                .min_by(|&i, &j| {
                    let cost = |k: usize| distance2(shown, points[k].at, half);
                    cost(i).total_cmp(&cost(j))
                })
                .unwrap_or(0);
            Anchor {
                at: heaviest.at,
                point,
            }
        });
        let p = points[anchor.point.min(points.len() - 1)].at;
        let off = distance2(
            [anchor.at[0] + self.target[0], anchor.at[1] + self.target[1]],
            p,
            half,
        );
        let aim = if followed.is_none() {
            Aim::Picked
        } else if off > SETTLED * SETTLED {
            Aim::Followed
        } else {
            Aim::Kept
        };
        if aim != Aim::Kept {
            self.target = wrap([p[0] - anchor.at[0], p[1] - anchor.at[1]], half);
        }
        self.anchor = Some(anchor);
        aim
    }

    /// The index of the point the framed body is put on, if any.
    pub fn point(&self) -> Option<usize> {
        self.anchor.map(|a| a.point)
    }

    /// Move `dt` seconds toward the target: exponentially, never faster
    /// than [`MAX_SPEED`], the shortest way round.
    pub fn step(&mut self, dt: f64) {
        let d = wrap(
            [
                self.target[0] - self.shift[0],
                self.target[1] - self.shift[1],
            ],
            self.half,
        );
        let ease = 1.0 - (-dt / EASE_SECONDS).exp();
        let mut m = [d[0] * ease, d[1] * ease];
        let len = m[0].hypot(m[1]);
        let most = MAX_SPEED * dt;
        if len > most {
            m = [m[0] * most / len, m[1] * most / len];
        }
        self.shift = wrap([self.shift[0] + m[0], self.shift[1] + m[1]], self.half);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::Rect;
    use crate::metrics::Body;

    fn one_screen() -> Desk {
        Desk::new(vec![Rect::new(0.0, 0.0, 1920.0, 1080.0)], 2.0)
    }

    fn near(a: [f64; 2], b: [f64; 2], eps: f64) -> bool {
        (a[0] - b[0]).abs() < eps && (a[1] - b[1]).abs() < eps
    }

    #[test]
    fn thirds_per_screen_and_mood() {
        let desk = one_screen();
        let e = crate::sizing::world_half_extent(desk.canvas);
        let p = points(&desk, Mood::Even);
        assert_eq!(p.len(), 4);
        // Bottom left, top right, top left, bottom right.
        assert!(near(p[0].at, [-e[0] / 3.0, -e[1] / 3.0], 1e-9));
        assert!(near(p[1].at, [e[0] / 3.0, e[1] / 3.0], 1e-9));
        assert!(near(p[2].at, [-e[0] / 3.0, e[1] / 3.0], 1e-9));
        assert!(near(p[3].at, [e[0] / 3.0, -e[1] / 3.0], 1e-9));
        assert_eq!(points(&desk, Mood::Rising), p[..2]);
        assert_eq!(points(&desk, Mood::Falling), p[2..]);

        // Two screens of different shapes: each its own thirds.
        let desk = Desk::new(
            vec![
                Rect::new(0.0, 0.0, 1920.0, 1080.0),
                Rect::new(1920.0, 0.0, 1080.0, 1920.0),
            ],
            2.0,
        );
        let p = points(&desk, Mood::Even);
        assert_eq!(p.len(), 8);
        for (i, &r) in desk.screens.iter().enumerate() {
            let (c, h) = desk.world_rect(r);
            assert!(near(
                p[i * 4 + 1].at,
                [c[0] + h[0] / 3.0, c[1] + h[1] / 3.0],
                1e-9
            ));
        }
    }

    /// A dense blob in an even haze is found where it is.
    #[test]
    fn a_blob_in_a_count_is_a_focus() {
        let (w, h) = (40, 20);
        let mut count = vec![2u32; w * h];
        for y in 13..16 {
            for x in 28..32 {
                count[y * w + x] = 60;
            }
        }
        let entities = count.iter().sum();
        let d = Density {
            width: w,
            height: h,
            count,
            cell_of: Vec::new(),
        };
        let half = [2.0, 1.0];
        let f = focuses_of(&d, entities, half, true);
        assert_eq!(f.len(), 1, "{f:?}");
        // Cells 28..32 × 13..16 span x 28..32 and y 13..16: centre (30, 14.5).
        let x = (30.0 / 40.0 * 2.0 - 1.0) * 2.0;
        let y = (14.5 / 20.0 * 2.0 - 1.0) * 1.0;
        assert!(near(f[0].at, [x, y], 1e-6), "{:?}", f[0].at);
    }

    #[test]
    fn wrap_is_the_shortest_way_round() {
        let half = [2.0, 1.0];
        assert!(near(wrap([0.5, -0.5], half), [0.5, -0.5], 1e-12));
        assert!(near(wrap([3.0, 1.5], half), [-1.0, -0.5], 1e-12));
        assert!(near(wrap([-3.0, -1.5], half), [1.0, 0.5], 1e-12));
        assert!(near(wrap([2.0, 0.0], half), [-2.0, 0.0], 1e-12));
    }

    #[test]
    fn focuses_are_the_heaviest_in_world_units() {
        let body = |x: f32, y: f32, mass: u32, nuclei: u32| Body {
            mass,
            area: 10,
            perimeter: 12,
            compactness: 0.8,
            centroid: [x, y],
            radius: 2.0,
            nuclei,
            variation: 0.0,
        };
        let seg = Segmentation {
            bodies: vec![
                body(10.0, 5.0, 100, 0),
                body(0.0, 0.0, 300, 0),
                body(15.0, 9.0, 100, 8),
            ],
            label: vec![],
        };
        let f = focuses(&seg, [20, 10], [2.0, 1.0], 2);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].weight, 300.0);
        assert_eq!(f[1].weight, 300.0, "knots count: 100 × (1 + 8/4)");
        // 15 cells of 20 across: half way from the centre to the right.
        assert!(near(f[1].at, [0.5 * 2.0, 0.8], 1e-6));
        // The middle of the grid is the world's centre.
        let f = focuses(&seg, [20, 10], [2.0, 1.0], 3);
        assert!(near(f[2].at, [0.0, 0.0], 1e-6));
    }

    /// Where `f` shows under `framer`'s target.
    fn shown(framer: &Framer, f: &Focus) -> [f64; 2] {
        [f.at[0] + framer.target[0], f.at[1] + framer.target[1]]
    }

    #[test]
    fn the_heaviest_body_goes_to_the_nearest_preferred_third() {
        let desk = one_screen();
        let e = crate::sizing::world_half_extent(desk.canvas);
        let pts = points(&desk, Mood::Even);
        // The heaviest just above and left of the centre: it goes to a
        // rising third (bottom left or top right), not the nearer top left.
        let f = [
            Focus {
                at: [-0.05, 0.05],
                weight: 10.0,
            },
            Focus {
                at: [0.9, -0.5],
                weight: 3.0,
            },
        ];
        let mut framer = Framer::new(e);
        assert_eq!(framer.aim(&f, &points(&desk, Mood::Rising)), Aim::Picked);
        let at = shown(&framer, &f[0]);
        assert!(
            [pts[0].at, pts[1].at].iter().any(|p| near(at, *p, 1e-9)),
            "{at:?}"
        );
        // Sombre: a falling third instead.
        let mut framer = Framer::new(e);
        framer.aim(&f, &points(&desk, Mood::Falling));
        let at = shown(&framer, &f[0]);
        assert!(
            [pts[2].at, pts[3].at].iter().any(|p| near(at, *p, 1e-9)),
            "{at:?}"
        );
    }

    #[test]
    fn the_framed_body_is_followed_not_swapped() {
        let desk = one_screen();
        let e = crate::sizing::world_half_extent(desk.canvas);
        let pts = points(&desk, Mood::Even);
        let mut framer = Framer::new(e);
        let mut a = Focus {
            at: [0.1, 0.1],
            weight: 10.0,
        };
        let b = Focus {
            at: [-0.8, 0.4],
            weight: 8.0,
        };
        framer.aim(&[a, b], &pts);
        let first = framer.target;
        // It wobbles in place: nothing moves.
        a.at = [0.13, 0.08];
        assert_eq!(framer.aim(&[a, b], &pts), Aim::Kept);
        assert_eq!(framer.target, first);
        // The other grows a little heavier: still the same body.
        let heavier = Focus { weight: 12.0, ..b };
        framer.aim(&[heavier, a], &pts);
        assert_eq!(framer.target, first);
        // It swims off: followed, onto the same point.
        a.at = [0.4, 0.2];
        assert_eq!(framer.aim(&[heavier, a], &pts), Aim::Followed);
        let point = shown(&framer, &a);
        assert!(pts.iter().any(|p| near(point, p.at, 1e-9)));
        assert!(!near(framer.target, first, 1e-3));
        // It is gone: the heaviest left is framed.
        assert_eq!(framer.aim(&[heavier], &pts), Aim::Picked);
        let at = shown(&framer, &heavier);
        assert!(pts.iter().any(|p| near(at, p.at, 1e-9)), "{at:?}");
    }

    #[test]
    fn the_framer_eases_slowly_the_short_way() {
        let half = [1.3, 0.75];
        let mut f = Framer::new(half);
        f.target = [-1.2, 0.0];
        f.shift = [1.2, 0.0];
        // 0.2 away round the seam, not 2.4 across.
        f.step(1.0);
        assert!(f.shift[0] > 1.2 || f.shift[0] < -1.2 + 0.2, "{:?}", f.shift);
        // Never faster than MAX_SPEED.
        let mut f = Framer::new(half);
        f.target = [1.0, 0.5];
        let before = f.shift;
        f.step(1.0);
        let moved = (f.shift[0] - before[0]).hypot(f.shift[1] - before[1]);
        assert!(moved <= MAX_SPEED + 1e-12, "{moved}");
        // Gets there in the end.
        for _ in 0..600 {
            f.step(1.0);
        }
        assert!(near(f.shift, f.target, 1e-3), "{:?}", f.shift);
    }
}
