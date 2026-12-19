//! Evolution: lineages by cohort. Each slot of the config buffer is a
//! lineage, its particles a fixed share of the world; now and then the
//! lineage whose bodies look least alive dies and is reborn as a child of
//! the best, with a mutated rule. A genetic algorithm with fixed slots: a
//! lineage is replaced, never grows (`research_notes/evolution/plan.md`).
//!
//! This module is the pure part: scoring a slot's particles, choosing a
//! replacement, breeding a child. The GPU driver is in `fluoddity-gpu`.

use crate::config::SimulationConfig;
use crate::metrics::{self, CreatureSize};
use crate::search::{Rng, mutate_rule, random_rule};

/// The density grid a world is scored on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    /// Cells across and down.
    pub cells: [usize; 2],
    /// The world's half extent, world units.
    pub half: [f32; 2],
    /// Whether the world wraps.
    pub wrap: bool,
}

/// What a slot's particles look like: how alive (the survey's taste, 0 to
/// 1: compact, persistent, detailed bodies, as a zoo or one organism),
/// and where its largest body is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Verdict {
    /// The taste score, 0 to 1; 0 with no bodies.
    pub score: f32,
    /// Bodies found.
    pub bodies: u32,
    /// The largest body's centre, world units, if any.
    pub centre: Option<[f32; 2]>,
    /// Its radius of gyration, world units.
    pub radius: f32,
}

/// Score one slot's particles from two samples of their positions `dt`
/// seconds apart (`a` first), as the survey scores a world: bodies are
/// cells at three times the slot's mean density grown through cells at
/// 1.5 times, 40 particles at least, followed by membership from `a` to
/// `b`.
pub fn score(a: &[[f32; 2]], b: &[[f32; 2]], dt: f32, grid: &Grid) -> Verdict {
    let [w, h] = grid.cells;
    let cells = w * h;
    if a.is_empty() || a.len() != b.len() || cells == 0 {
        return Verdict {
            score: 0.0,
            bodies: 0,
            centre: None,
            radius: 0.0,
        };
    }
    let mean = a.len() as f32 / cells as f32;
    let enter = (3.0 * mean).ceil().max(2.0) as u32;
    let stay = (1.5 * mean).ceil().max(1.0) as u32;
    let da = metrics::density(a, grid.half, w, h);
    let db = metrics::density(b, grid.half, w, h);
    let sa = metrics::segment(&da, enter, stay, 40, grid.wrap);
    let sb = metrics::segment(&db, enter, stay, 40, grid.wrap);
    let tracks = metrics::track(&sa, &da.cell_of, &sb, &db.cell_of, grid.cells, grid.wrap);
    let size = CreatureSize {
        min: 40,
        max: a.len() as u32,
        moving: 2.0,
    };
    let stats = metrics::body_stats(&sa, &tracks, dt, a.len() as u32, cells, size);
    let largest = sa.bodies.iter().max_by_key(|b| b.mass);
    let to_world = |c: [f32; 2]| {
        [
            (c[0] / w as f32 * 2.0 - 1.0) * grid.half[0],
            (c[1] / h as f32 * 2.0 - 1.0) * grid.half[1],
        ]
    };
    Verdict {
        score: if sa.bodies.is_empty() {
            0.0
        } else {
            stats.taste
        },
        bodies: sa.bodies.len() as u32,
        centre: largest.map(|b| to_world(b.centroid)),
        radius: largest.map_or(0.0, |b| b.radius * 2.0 * grid.half[0] / w as f32),
    }
}

/// When a lineage is replaced.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Policy {
    /// The best must beat the worst by this much (score), else the world
    /// just lives.
    pub gap: f32,
    /// No founder's lineages may hold more than this share of the slots
    /// (diversity: the score's favourite must not fill the world).
    pub max_share: f32,
    /// How far a child's rule is mutated from its parent's.
    pub amount: f64,
}

impl Default for Policy {
    fn default() -> Policy {
        Policy {
            gap: 0.25,
            max_share: 0.34,
            amount: 0.2,
        }
    }
}

/// A replacement: slot `dead` is reborn as a child of slot `parent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Replacement {
    /// The slot that dies.
    pub dead: usize,
    /// The slot it is bred from.
    pub parent: usize,
}

/// Which slot, if any, dies now, and who its parent is: the lowest scorer
/// dies when some slot with a body beats it by `policy.gap` and that
/// slot's founder (`founders[slot]`, the slot each lineage began as) holds
/// under `policy.max_share` of the slots; the best such slot is the parent.
pub fn select(verdicts: &[Verdict], founders: &[usize], policy: &Policy) -> Option<Replacement> {
    let n = verdicts.len();
    if n < 2 || founders.len() != n {
        return None;
    }
    let dead = (0..n).min_by(|&i, &j| verdicts[i].score.total_cmp(&verdicts[j].score))?;
    let share =
        |founder: usize| founders.iter().filter(|&&f| f == founder).count() as f32 / n as f32;
    let mut order: Vec<usize> = (0..n).filter(|&i| i != dead).collect();
    order.sort_by(|&i, &j| verdicts[j].score.total_cmp(&verdicts[i].score));
    order
        .into_iter()
        .find(|&i| {
            verdicts[i].centre.is_some()
                && verdicts[i].score - verdicts[dead].score >= policy.gap
                && share(founders[i]) < policy.max_share
        })
        .map(|parent| Replacement { dead, parent })
}

/// A child of `parent` (its slot as the GPU holds it, rule baked): the
/// rule mutated by `policy.amount`, and now and then a sense nudged.
pub fn child(parent: &SimulationConfig, policy: &Policy, rng: &mut Rng) -> SimulationConfig {
    let mut c = parent.clone();
    c.rule = mutate_rule(&parent.rule, policy.amount, rng);
    if rng.unit() < 0.3 {
        let factor = (0.1 * rng.normal()).exp();
        if rng.unit() < 0.5 {
            c.sensor_distance *= factor;
        } else {
            c.sensor_angle *= factor;
        }
    }
    c
}

/// A primordial world: `n` lineages with `parent`'s physics and a fresh
/// random rule each, one cohort apiece, as species for
/// `Simulation::set_species` (every slot an even share of the particles).
pub fn primordial(
    parent: &SimulationConfig,
    n: usize,
    rng: &mut Rng,
) -> Vec<(SimulationConfig, usize)> {
    (0..n.max(2))
        .map(|_| {
            let mut c = parent.clone();
            c.cohorts = 1;
            c.rule = random_rule(rng);
            c.mutation_seed = rng.unit();
            (c, 1)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> Grid {
        Grid {
            cells: [80, 45],
            half: [1.33, 0.75],
            wrap: true,
        }
    }

    /// A compact blob round `c` of `n` particles, jittered by `seed`.
    fn blob(c: [f32; 2], r: f32, n: usize, seed: u64) -> Vec<[f32; 2]> {
        let mut rng = Rng::new(seed);
        (0..n)
            .map(|_| {
                let a = std::f64::consts::TAU * rng.unit();
                let d = f64::from(r) * rng.unit().sqrt();
                [c[0] + (d * a.cos()) as f32, c[1] + (d * a.sin()) as f32]
            })
            .collect()
    }

    fn haze(n: usize, seed: u64) -> Vec<[f32; 2]> {
        let mut rng = Rng::new(seed);
        (0..n)
            .map(|_| {
                [
                    (rng.unit() as f32 * 2.0 - 1.0) * 1.33,
                    (rng.unit() as f32 * 2.0 - 1.0) * 0.75,
                ]
            })
            .collect()
    }

    #[test]
    fn a_body_scores_and_haze_does_not() {
        let g = grid();
        // The same blob twice (persistent), drifting a little.
        let a = blob([0.3, -0.1], 0.08, 3000, 1);
        let b: Vec<[f32; 2]> = a.iter().map(|p| [p[0] + 0.005, p[1]]).collect();
        let v = score(&a, &b, 0.5, &g);
        assert!(v.bodies >= 1 && v.score > 0.5, "{v:?}");
        let c = v.centre.unwrap();
        assert!(
            (c[0] - 0.3).abs() < 0.05 && (c[1] + 0.1).abs() < 0.05,
            "{c:?}"
        );
        assert!(v.radius > 0.02 && v.radius < 0.1, "{}", v.radius);
        let h = score(&haze(3000, 2), &haze(3000, 3), 0.5, &g);
        assert!(h.score < 0.1 && h.centre.is_none(), "{h:?}");
        assert_eq!(score(&[], &[], 0.5, &g).score, 0.0);
    }

    #[test]
    fn the_worst_dies_as_the_best_s_child_within_the_share_cap() {
        let v = |score: f32, body: bool| Verdict {
            score,
            bodies: u32::from(body),
            centre: body.then_some([0.0, 0.0]),
            radius: 0.05,
        };
        let policy = Policy::default();
        let verdicts = [v(0.9, true), v(0.1, false), v(0.6, true), v(0.5, true)];
        let founders = [0, 1, 2, 3];
        assert_eq!(
            select(&verdicts, &founders, &policy),
            Some(Replacement { dead: 1, parent: 0 })
        );
        // The best's founder already holds a third: the next best parents.
        let founders = [0, 1, 0, 3];
        assert_eq!(
            select(&verdicts, &founders, &policy),
            Some(Replacement { dead: 1, parent: 3 })
        );
        // Nobody beats the worst by the gap: the world just lives.
        let close = [v(0.5, true), v(0.4, true), v(0.45, true)];
        assert_eq!(select(&close, &[0, 1, 2], &policy), None);
        // A parent needs a body to bud from.
        let bodiless = [v(0.9, false), v(0.1, false)];
        assert_eq!(select(&bodiless, &[0, 1], &policy), None);
        assert_eq!(select(&verdicts[..1], &founders[..1], &policy), None);
    }

    #[test]
    fn children_and_primordial_worlds_are_seeded() {
        let parent = crate::preset::find("Orchids").unwrap().saved.configs[0].clone();
        let policy = Policy::default();
        let a = child(&parent, &policy, &mut Rng::new(5));
        let b = child(&parent, &policy, &mut Rng::new(5));
        assert_eq!(a, b);
        assert_ne!(a.rule, parent.rule);
        assert_eq!(a.rule.len(), parent.rule.len());
        assert_eq!(a.cohorts, parent.cohorts);
        let p = primordial(&parent, 12, &mut Rng::new(9));
        assert_eq!(p.len(), 12);
        assert!(p.iter().all(|(c, copies)| c.cohorts == 1 && *copies == 1));
        assert_ne!(p[0].0.rule, p[1].0.rule);
        assert_eq!(p[0].0.drag, parent.drag);
    }
}
