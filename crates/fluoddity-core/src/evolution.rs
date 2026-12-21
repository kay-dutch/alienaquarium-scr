//! Evolution: lineages by cohort. Each slot of the config buffer is a
//! lineage, its particles a fixed share of the world; now and then the
//! lineage whose bodies look least alive dies and is reborn as a child of
//! the best, with a mutated rule. A genetic algorithm with fixed slots: a
//! lineage is replaced, never grows (`research_notes/evolution/plan.md`).
//!
//! This module is the pure part: scoring a slot's particles, choosing a
//! replacement, breeding a child. The GPU driver is in `fluoddity-gpu`.

use crate::config::SimulationConfig;
use crate::metrics;
use crate::search::{Rng, mutate_rule};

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

/// What a slot's particles look like: how alive (0 to 1: its particles in
/// compact, persistent bodies with knots inside), and where its largest
/// body is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Verdict {
    /// The lineage score, 0 to 1; 0 with no bodies.
    pub score: f32,
    /// Bodies found.
    pub bodies: u32,
    /// The largest body's centre, world units, if any.
    pub centre: Option<[f32; 2]>,
    /// Its radius of gyration, world units.
    pub radius: f32,
}

/// Knots inside a body counted as fully detailed.
const DETAIL_KNOTS: f32 = 6.0;

/// Score one slot's particles from two samples of their positions `dt`
/// seconds apart (`a` first). Bodies as the survey finds them (cells at
/// three times the slot's mean density grown through cells at 1.5 times,
/// 40 particles at least, followed by membership from `a` to `b`); the
/// score is the mass-weighted mean over the bodies of persistence x
/// detail (knots, up to [`DETAIL_KNOTS`]) x the square root of
/// compactness, times the share of the slot's particles in bodies.
///
/// Not the survey's taste: its single-organism part measures the largest
/// body against the particles counted, and a lineage's own particles in
/// one clump made a "perfect giant" (every clumping lineage scored 1.0 and
/// evolution bred blobs). This score cannot be won by clumping: a smooth
/// blob has no knots, a streak is not compact, haze is not bound.
pub fn score(a: &[[f32; 2]], b: &[[f32; 2]], _dt: f32, grid: &Grid) -> Verdict {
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
    let total = a.len() as f32;
    let (mut weighted, mut bound) = (0f32, 0f32);
    for (body, t) in sa.bodies.iter().zip(&tracks) {
        let m = body.mass as f32;
        let detail = (body.nuclei as f32 / DETAIL_KNOTS).min(1.0);
        weighted += m * t.persistence * detail * body.compactness.clamp(0.0, 1.0).sqrt();
        bound += m;
    }
    let lineage = if bound > 0.0 {
        weighted / bound * (bound / total).min(1.0)
    } else {
        0.0
    };
    let largest = sa.bodies.iter().max_by_key(|b| b.mass);
    let to_world = |c: [f32; 2]| {
        [
            (c[0] / w as f32 * 2.0 - 1.0) * grid.half[0],
            (c[1] / h as f32 * 2.0 - 1.0) * grid.half[1],
        ]
    };
    Verdict {
        score: lineage,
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
    /// Scoring rounds without a birth after which the gap is waived (0:
    /// never), so that a world whose lineages all score alike still
    /// evolves: the owner wants every Evolution world evolving within its
    /// first minute (a rich world like Hungry Hungry Hippos gave no birth in
    /// five).
    pub patience: u32,
}

impl Default for Policy {
    fn default() -> Policy {
        Policy {
            gap: 0.25,
            max_share: 0.34,
            amount: 0.2,
            patience: 2,
        }
    }
}

/// The gap a birth needs after `quiet` scoring rounds without one: the
/// policy's, or none once its patience has run out.
pub fn gap_for(policy: &Policy, quiet: u32) -> f32 {
    if policy.patience > 0 && quiet >= policy.patience {
        0.0
    } else {
        policy.gap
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
/// not `protected` (a newborn, still forming) dies when some slot with a body beats it by `policy.gap` and that
/// slot's founder (`founders[slot]`, the slot each lineage began as) holds
/// under `policy.max_share` of the slots; the best such slot is the parent.
pub fn select(
    verdicts: &[Verdict],
    founders: &[usize],
    protected: &[bool],
    policy: &Policy,
) -> Option<Replacement> {
    let n = verdicts.len();
    if n < 2 || founders.len() != n || protected.len() != n {
        return None;
    }
    let dead = (0..n)
        .filter(|&i| !protected[i])
        .min_by(|&i, &j| verdicts[i].score.total_cmp(&verdicts[j].score))?;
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

/// How far round the colour wheel a newborn species' hue turns from its
/// parent's, in turns (drawn between the two): far enough to read as a new
/// colour, so a birth shows, rather than the parent's twin.
pub const NEWBORN_HUE_TURN: (f64, f64) = (0.25, 0.75);

/// A newborn's hue turn, in turns ([`NEWBORN_HUE_TURN`]): one draw per
/// birth, for every tissue of the child, so its inner colours keep their
/// relations.
pub fn newborn_hue_turn(rng: &mut Rng) -> f64 {
    let (lo, hi) = NEWBORN_HUE_TURN;
    lo + (hi - lo) * rng.unit()
}

/// `config`'s colour turned `turn` turns round the wheel (its hue offset;
/// the display's `hue = A * signal + B` is periodic).
pub fn recolour(config: &mut SimulationConfig, turn: f64) {
    config.color_offset = (config.color_offset + turn).rem_euclid(1.0);
}

/// How far a primordial lineage's rule is mutated from its parent's.
pub const PRIMORDIAL_AMOUNT: f64 = 0.25;

/// A primordial world: `n` lineages with `parent`'s physics, each its
/// rule strongly mutated ([`PRIMORDIAL_AMOUNT`]), one cohort apiece, as
/// species for `Simulation::set_species` (every slot an even share of the
/// particles). Not fresh random rules: with a zoo's physics those streamed
/// as diagonal filaments and never formed creatures in five minutes.
pub fn primordial(
    parent: &SimulationConfig,
    n: usize,
    rng: &mut Rng,
) -> Vec<(SimulationConfig, usize)> {
    (0..n.max(2))
        .map(|_| {
            let mut c = parent.clone();
            c.cohorts = 1;
            c.rule = mutate_rule(&parent.rule, PRIMORDIAL_AMOUNT, rng);
            c.mutation_seed = rng.unit();
            (c, 1)
        })
        .collect()
}

/// Syllables lineage names are made of: an opening, a middle and an
/// ending, read as made-up creature names (Velora, Thessa, Ombrix).
const OPENINGS: [&str; 16] = [
    "V", "Th", "Om", "S", "K", "L", "M", "Ar", "El", "Z", "Qu", "N", "D", "Gr", "Cal", "Ser",
];
const MIDDLES: [&str; 8] = ["e", "a", "o", "i", "u", "ae", "y", "io"];
const ENDINGS: [&str; 12] = [
    "lora", "ssa", "brix", "lyn", "nix", "ra", "ven", "lith", "dos", "rule", "mara", "thys",
];

/// Names for `n` lineages from `seed`: made-up creature names, all
/// different.
pub fn lineage_names(seed: u64, n: usize) -> Vec<String> {
    let mut rng = Rng::new(seed ^ 0x6e61_6d65);
    let mut names: Vec<String> = Vec::with_capacity(n);
    while names.len() < n {
        let name = format!(
            "{}{}{}",
            OPENINGS[rng.below(OPENINGS.len())],
            MIDDLES[rng.below(MIDDLES.len())],
            ENDINGS[rng.below(ENDINGS.len())]
        );
        // 1 536 combinations: past that many lineages, number the rest.
        if !names.contains(&name) {
            names.push(name);
        } else if names.len() >= OPENINGS.len() * MIDDLES.len() * ENDINGS.len() {
            names.push(format!("{name} {}", names.len() + 1));
        }
    }
    names
}

/// The words for the `nth` child (1 = the first).
fn ordinal(nth: u32) -> String {
    const WORDS: [&str; 10] = [
        "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth",
        "tenth",
    ];
    WORDS
        .get(nth.saturating_sub(1) as usize)
        .map_or_else(|| format!("{nth}th"), |w| (*w).to_owned())
}

/// What a birth is called: "A child of Velora was born" (`depth` one,
/// the founder's first child), "A third child of Velora was born" (`nth`:
/// its children so far, this one included), "A grandchild of Velora was
/// born", "A great-grandchild of Velora was born", then "A descendant of
/// Velora was born".
pub fn birth_words(name: &str, depth: u32, nth: u32) -> String {
    let who = match depth {
        0 | 1 if nth <= 1 => "A child".to_owned(),
        0 | 1 => format!("A {} child", ordinal(nth)),
        2 => "A grandchild".to_owned(),
        3 => "A great-grandchild".to_owned(),
        _ => "A descendant".to_owned(),
    };
    format!("{who} of {name} was born")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patience_waives_the_gap() {
        let p = Policy::default();
        assert_eq!(gap_for(&p, 0), p.gap);
        assert_eq!(gap_for(&p, p.patience - 1), p.gap);
        assert_eq!(gap_for(&p, p.patience), 0.0);
        let never = Policy {
            patience: 0,
            ..Policy::default()
        };
        assert_eq!(gap_for(&never, 100), never.gap);
    }

    #[test]
    fn a_newborn_turns_to_a_new_colour() {
        let mut rng = Rng::new(7);
        for _ in 0..100 {
            let turn = newborn_hue_turn(&mut rng);
            assert!((NEWBORN_HUE_TURN.0..=NEWBORN_HUE_TURN.1).contains(&turn));
            let mut c = crate::preset::shipped()[0].saved.configs[0].clone();
            c.color_offset = 0.9;
            recolour(&mut c, turn);
            assert!((0.0..1.0).contains(&c.color_offset));
            // At least a quarter turn away round the wheel, either way.
            let d = (c.color_offset - 0.9).rem_euclid(1.0);
            assert!(d.min(1.0 - d) >= 0.25 - 1e-9, "{d}");
        }
    }

    fn grid() -> Grid {
        // As a 640x360 world is scored: four texels to a cell.
        Grid {
            cells: [160, 90],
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

    /// A body with knots inside, round `c`: a diffuse disc and `knots`
    /// dense spots within it.
    fn knotted(c: [f32; 2], knots: usize, seed: u64) -> Vec<[f32; 2]> {
        let mut p = blob(c, 0.15, 2000, seed);
        for k in 0..knots {
            let a = std::f32::consts::TAU * k as f32 / knots as f32;
            let at = [c[0] + 0.09 * a.cos(), c[1] + 0.09 * a.sin()];
            p.extend(blob(at, 0.012, 300, seed + 1 + k as u64));
        }
        p
    }

    #[test]
    fn knotted_bodies_beat_smooth_blobs_and_haze() {
        let g = grid();
        let drift =
            |a: &[[f32; 2]]| -> Vec<[f32; 2]> { a.iter().map(|p| [p[0] + 0.005, p[1]]).collect() };
        let a = knotted([0.3, -0.1], 6, 1);
        let v = score(&a, &drift(&a), 0.5, &g);
        assert!(v.bodies >= 1, "{v:?}");
        let c = v.centre.unwrap();
        assert!(
            (c[0] - 0.3).abs() < 0.05 && (c[1] + 0.1).abs() < 0.05,
            "{c:?}"
        );
        assert!(v.radius > 0.02 && v.radius < 0.15, "{}", v.radius);
        // Clumping alone does not win: a smooth blob of as many particles.
        let smooth = blob([0.3, -0.1], 0.08, a.len(), 9);
        let s = score(&smooth, &drift(&smooth), 0.5, &g);
        assert!(
            v.score > s.score + 0.2,
            "knotted {} vs smooth {}",
            v.score,
            s.score
        );
        let h = score(&haze(3000, 2), &haze(3000, 3), 0.5, &g);
        assert!(h.score < 0.05 && h.centre.is_none(), "{h:?}");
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
            select(&verdicts, &founders, &[false; 4], &policy),
            Some(Replacement { dead: 1, parent: 0 })
        );
        // The best's founder already holds a third: the next best parents.
        let founders = [0, 1, 0, 3];
        assert_eq!(
            select(&verdicts, &founders, &[false; 4], &policy),
            Some(Replacement { dead: 1, parent: 3 })
        );
        // A newborn is spared: the next lowest dies instead.
        assert_eq!(
            select(
                &verdicts,
                &[0, 1, 2, 3],
                &[false, true, false, false],
                &policy
            ),
            Some(Replacement { dead: 3, parent: 0 })
        );
        // Nobody beats the worst by the gap: the world just lives.
        let close = [v(0.5, true), v(0.4, true), v(0.45, true)];
        assert_eq!(select(&close, &[0, 1, 2], &[false; 3], &policy), None);
        // A parent needs a body to bud from.
        let bodiless = [v(0.9, false), v(0.1, false)];
        assert_eq!(select(&bodiless, &[0, 1], &[false; 2], &policy), None);
        assert_eq!(
            select(&verdicts[..1], &founders[..1], &[false], &policy),
            None
        );
    }

    #[test]
    fn lineages_are_named_and_births_told() {
        let names = lineage_names(7, 64);
        assert_eq!(names.len(), 64);
        assert_eq!(names, lineage_names(7, 64));
        assert_ne!(names, lineage_names(8, 64));
        let mut unique = names.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), 64, "{names:?}");
        assert!(
            names
                .iter()
                .all(|n| n.len() >= 4 && n.chars().next().unwrap().is_uppercase())
        );
        // More lineages than combinations still get names, all different.
        let many = lineage_names(1, 1600);
        let mut u = many.clone();
        u.sort();
        u.dedup();
        assert_eq!(u.len(), 1600);
        // The owner's wording: "A child of <this> was born".
        assert_eq!(birth_words("Velora", 1, 1), "A child of Velora was born");
        assert_eq!(
            birth_words("Velora", 1, 3),
            "A third child of Velora was born"
        );
        assert_eq!(
            birth_words("Velora", 1, 12),
            "A 12th child of Velora was born"
        );
        assert_eq!(
            birth_words("Velora", 2, 1),
            "A grandchild of Velora was born"
        );
        assert_eq!(
            birth_words("Velora", 3, 4),
            "A great-grandchild of Velora was born"
        );
        assert_eq!(
            birth_words("Velora", 6, 1),
            "A descendant of Velora was born"
        );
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
