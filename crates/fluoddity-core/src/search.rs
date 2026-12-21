//! New presets to try: the candidates of the creature finder.
//!
//! Two kinds, both reproducible from a seed:
//!
//! - **Fresh**: a parent preset's whole parameter set (so the physics
//!   stays coherent) with a new random rule, drawn as upstream's
//!   `generate_random_centers` draws one (frequencies in ±(1 + 2u²),
//!   amplitudes in ±1).
//! - **Mutant**: a parent preset with its rule perturbed (amplitudes
//!   shifted, frequencies scaled) and a few parameters nudged.
//!
//! Rules are written out as explicit numbers rather than left to the
//! GPU's seeded generator, whose float hashing differs between GPUs: a
//! candidate found on one machine is the same rule on another. (A preset
//! with several cohorts still mutates per cohort on the GPU.)

use crate::config::{RULE_FLOATS, SimulationConfig};
use crate::preset::{Preset, SavedConfig};

/// A small, fast, seedable generator (SplitMix64).
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    /// A generator from `seed`.
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in [-1, 1).
    pub fn signed(&mut self) -> f64 {
        2.0 * self.unit() - 1.0
    }

    /// Standard normal (Box–Muller).
    pub fn normal(&mut self) -> f64 {
        let u = self.unit().max(1e-12);
        let v = self.unit();
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
    }

    /// An index below `n`.
    pub fn below(&mut self, n: usize) -> usize {
        (self.unit() * n as f64) as usize % n.max(1)
    }
}

/// How a candidate was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A parent's parameters with a new random rule.
    Fresh,
    /// A parent with its rule and parameters perturbed.
    Mutant,
    /// A gentle mutant: the rule alone changed, by [`VARIANT_AMOUNT`]; the
    /// physics, the trail memory and the cohorts' species the parent's. A
    /// variation of the world rather than a new one (the showcase's pairs:
    /// a [`Kind::Mutant`] turned a quarter of them to haze or soup).
    Variant,
}

/// How far a [`Kind::Variant`]'s rule is mutated (a [`Kind::Mutant`]'s:
/// 0.15).
pub const VARIANT_AMOUNT: f64 = 0.06;

/// The most a nudge may bring drag's magnitude to (unless the parent's is
/// already beyond it): past 1, velocities grow without bound.
pub const DRAG_LIMIT: f64 = 0.97;

/// A random rule as upstream draws one: per centre, a frequency scale
/// 1 + 2u², frequencies uniform in ±scale, amplitudes uniform in ±1.
pub fn random_rule(rng: &mut Rng) -> Vec<f64> {
    let mut rule = Vec::with_capacity(RULE_FLOATS);
    for _ in 0..10 {
        let u = rng.unit();
        let scale = 1.0 + 2.0 * u * u;
        for _ in 0..4 {
            rule.push(rng.signed() * scale);
        }
        for _ in 0..4 {
            rule.push(rng.signed());
        }
    }
    rule
}

/// `rule` perturbed: each amplitude shifted by N(0, `amount`), each
/// frequency scaled by 1 + N(0, `amount`/2).
pub fn mutate_rule(rule: &[f64], amount: f64, rng: &mut Rng) -> Vec<f64> {
    rule.chunks(8)
        .flat_map(|centre| {
            let freq: Vec<f64> = centre[..4]
                .iter()
                .map(|f| f * (1.0 + 0.5 * amount * rng.normal()))
                .collect();
            let amp: Vec<f64> = centre[4..]
                .iter()
                .map(|a| a + amount * rng.normal())
                .collect();
            freq.into_iter().chain(amp)
        })
        .collect()
}

/// The trail persistence with its half-life (in steps) scaled by
/// e^(0.7 `shift`), `shift` in -1..1, kept within [`PERSISTENCE`].
pub fn trail_memory(persistence: f64, shift: f64) -> f64 {
    let p = persistence.clamp(PERSISTENCE.0, PERSISTENCE.1);
    let half_life = 0.5f64.ln() / p.ln() * (0.7 * shift).exp();
    f64::from(
        0.5f64
            .powf(1.0 / half_life)
            .clamp(PERSISTENCE.0, PERSISTENCE.1) as f32,
    )
}

/// The trail persistence the search keeps to: from short memory (half-life
/// about 10 steps) to long (about 90).
pub const PERSISTENCE: (f64, f64) = (0.93, 0.992);

/// A candidate from `parent`, of `kind`, notes saying where it came from.
pub fn candidate(parent: &Preset, kind: Kind, rng: &mut Rng) -> SavedConfig {
    candidate_with(parent, kind, VARIANT_AMOUNT, rng)
}

/// [`candidate`], a [`Kind::Variant`]'s rule mutated by `variant_amount`
/// instead of [`VARIANT_AMOUNT`] (a family's search can take larger steps
/// with the physics still kept).
pub fn candidate_with(
    parent: &Preset,
    kind: Kind,
    variant_amount: f64,
    rng: &mut Rng,
) -> SavedConfig {
    let mut saved = parent.saved.clone();
    let config: &mut SimulationConfig = &mut saved.configs[0];
    match kind {
        Kind::Fresh => {
            config.rule = random_rule(rng);
        }
        Kind::Mutant => {
            config.rule = mutate_rule(&config.rule, 0.15, rng);
            // Nudge a few physics settings by up to ±15 %.
            let nudge = |x: &mut f64, rng: &mut Rng| *x *= 1.0 + 0.15 * rng.signed();
            match rng.below(4) {
                0 => nudge(&mut config.sensor_gain, rng),
                1 => nudge(&mut config.sensor_angle, rng),
                2 => nudge(&mut config.sensor_distance, rng),
                _ => {
                    let limit = DRAG_LIMIT.max(config.drag.abs());
                    nudge(&mut config.drag, rng);
                    config.drag = config.drag.clamp(-limit, limit);
                }
            }
            if rng.unit() < 0.5 {
                nudge(&mut config.global_force_mult, rng);
            }
        }
        Kind::Variant => {
            config.rule = mutate_rule(&config.rule, variant_amount, rng);
        }
    }
    if kind != Kind::Variant {
        // A new cohort mutation, so even the cohorts are new species.
        config.mutation_seed = rng.unit();
        // Half the candidates remember their trails longer or shorter: the
        // half-life scaled by up to e^0.7 either way. Long memory is what
        // gives bodies limbs and inner structure (aphid91's presets sit
        // near 0.98, Fluoddity-Web's mostly at 0.938, where bodies round
        // into discs).
        if rng.unit() < 0.5 {
            saved.world.trail_persistence =
                trail_memory(saved.world.trail_persistence, rng.signed());
        }
    }
    // f32 values, as upstream's files hold and the GPU reads: they also
    // survive the file format exactly.
    let f32ed = |x: &mut f64| *x = f64::from(*x as f32);
    config.rule.iter_mut().for_each(f32ed);
    for x in [
        &mut config.mutation_seed,
        &mut config.sensor_gain,
        &mut config.sensor_angle,
        &mut config.sensor_distance,
        &mut config.global_force_mult,
        &mut config.drag,
    ] {
        f32ed(x);
    }
    saved.notes = format!(
        "{} of {} ({}).",
        match kind {
            Kind::Fresh => "A fresh rule with the parameters",
            Kind::Mutant => "A mutant",
            Kind::Variant => "A variant",
        },
        parent.name,
        parent.category
    );
    saved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_is_reproducible_and_spread() {
        let (mut a, mut b) = (Rng::new(7), Rng::new(7));
        let xs: Vec<f64> = (0..1000).map(|_| a.unit()).collect();
        assert!(
            xs.iter()
                .zip((0..1000).map(|_| b.unit()))
                .all(|(x, y)| *x == y)
        );
        let mean = xs.iter().sum::<f64>() / 1000.0;
        assert!((mean - 0.5).abs() < 0.05, "{mean}");
        assert!(xs.iter().all(|x| (0.0..1.0).contains(x)));
        let mut c = Rng::new(3);
        let n: Vec<f64> = (0..4000).map(|_| c.normal()).collect();
        let m = n.iter().sum::<f64>() / 4000.0;
        let v = n.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / 4000.0;
        assert!(m.abs() < 0.06 && (v - 1.0).abs() < 0.1, "{m} {v}");
    }

    #[test]
    fn random_rules_follow_upstreams_ranges() {
        let mut rng = Rng::new(1);
        let rule = random_rule(&mut rng);
        assert_eq!(rule.len(), RULE_FLOATS);
        for centre in rule.chunks(8) {
            assert!(centre[..4].iter().all(|f| f.abs() <= 3.0));
            assert!(centre[4..].iter().all(|a| a.abs() <= 1.0));
        }
        // Not the zero sentinel that asks the GPU for a seeded rule.
        assert!(rule[..4].iter().any(|&f| f != 0.0));
    }

    #[test]
    fn trail_memory_scales_the_half_life() {
        let half = |p: f64| 0.5f64.ln() / p.ln();
        // 0.938 is about 11 steps; up by e^0.7 is about 22.
        let up = trail_memory(0.938, 1.0);
        assert!((half(up) / half(0.938) - 0.7f64.exp()).abs() < 0.02, "{up}");
        assert!(trail_memory(0.938, -1.0) < 0.938);
        assert_eq!(trail_memory(0.95, 0.0), f64::from(0.95f32));
        // Kept within the range.
        assert_eq!(trail_memory(0.991, 1.0), f64::from(PERSISTENCE.1 as f32));
        assert_eq!(trail_memory(0.9, -1.0), f64::from(PERSISTENCE.0 as f32));
    }

    #[test]
    fn variants_change_the_rule_alone() {
        let parent = crate::preset::find("Brittlestar").unwrap();
        let v = candidate(&parent, Kind::Variant, &mut Rng::new(3));
        let (p, c) = (&parent.saved.configs[0], &v.configs[0]);
        assert_ne!(c.rule, p.rule);
        assert_eq!(v.world, parent.saved.world);
        // The same in all but the rule (values as f32, as the GPU reads them).
        assert_eq!(c.mutation_seed, f64::from(p.mutation_seed as f32));
        assert_eq!(
            SimulationConfig {
                rule: p.rule.clone(),
                mutation_seed: p.mutation_seed,
                ..c.clone()
            },
            *p
        );
        // Gently: under half a mutant's change.
        let shift = |a: &[f64]| {
            a.iter()
                .zip(&p.rule)
                .map(|(x, y)| (x - y).abs())
                .sum::<f64>()
        };
        let m = candidate(&parent, Kind::Mutant, &mut Rng::new(3));
        assert!(shift(&c.rule) < 0.5 * shift(&m.configs[0].rule));
    }

    #[test]
    fn nudged_drag_stays_stable() {
        let mut parent = crate::preset::find("Orchids").unwrap();
        parent.saved.configs[0].drag = 0.95;
        for seed in 0..200 {
            let c = candidate(&parent, Kind::Mutant, &mut Rng::new(seed));
            assert!(
                c.configs[0].drag.abs() <= DRAG_LIMIT + 1e-6,
                "{}",
                c.configs[0].drag
            );
        }
    }

    #[test]
    fn candidates_keep_the_parents_shape() {
        let parent = crate::preset::find("Orchids").unwrap();
        let mut rng = Rng::new(42);
        for kind in [Kind::Fresh, Kind::Mutant] {
            let c = candidate(&parent, kind, &mut rng);
            let (p, k) = (&parent.saved.configs[0], &c.configs[0]);
            assert_eq!(k.rule.len(), RULE_FLOATS);
            assert_ne!(k.rule, p.rule);
            assert_eq!(k.cohorts, p.cohorts);
            assert_eq!(k.initial_conditions, p.initial_conditions);
            assert_eq!(c.world.boundary, parent.saved.world.boundary);
            assert_eq!(c.world.trail_diffusion, parent.saved.world.trail_diffusion);
            let p = c.world.trail_persistence;
            assert!((PERSISTENCE.0..=PERSISTENCE.1).contains(&p), "{p}");
            assert!(c.notes.contains("Orchids"));
            // And it survives the file format.
            let json = serde_json::to_string(&crate::preset::to_document(&c)).unwrap();
            assert_eq!(crate::preset::parse(&json, "c").unwrap(), c);
        }
        // A mutant stays near its parent.
        let m = candidate(&parent, Kind::Mutant, &mut Rng::new(5));
        let shift: f64 = m.configs[0]
            .rule
            .iter()
            .zip(&parent.saved.configs[0].rule)
            .map(|(a, b)| (a - b).abs())
            .sum::<f64>()
            / RULE_FLOATS as f64;
        assert!(shift < 0.3, "{shift}");
    }
}
