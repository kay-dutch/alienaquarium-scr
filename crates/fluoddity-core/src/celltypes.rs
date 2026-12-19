//! Cell types: multicellular bodies. A particle switches between a
//! cohort's rules by where it is in its body, so one lineage can grow
//! tissues (walls and strands that behave unlike the flesh between them).
//!
//! Every cohort gets one slot per type, cohort-major (`slot = cohort x
//! types + type`); the types share all of the cohort's physics and differ
//! in their rule only (type `t` > 0 is the cohort's rule mutated by
//! [`CellTypes::amount`], related tissues of one creature). A particle
//! keeps its type in its stored slot. Each step it compares the trail
//! strength where it stands with the mean of a ring round it a sensor
//! length out: a ridge (a wall or a strand, the trail [`CellTypes::enter`]
//! times its surroundings or more) makes it type 1, and back under
//! [`CellTypes::leave`] it returns to type 0 (hysteresis, so particles do
//! not flicker). `entityUpdate.wgsl` (marked) does this on the GPU;
//! [`next_type`] is its mirror.

use crate::config::SimulationConfig;
use crate::search::{Rng, mutate_rule};

/// The most cell types (the shader's choice is a ridge test: two).
pub const MAX_TYPES: u32 = 2;

/// Cell types for a world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellTypes {
    /// Types per cohort: 1 is off (upstream's one rule per cohort).
    pub types: u32,
    /// A particle becomes type 1 at this ratio of its trail to its ring's.
    pub enter: f32,
    /// ...and returns to type 0 below this one.
    pub leave: f32,
    /// How far type 1's rule is mutated from the cohort's.
    pub amount: f64,
    /// Type rules are drawn from this.
    pub seed: u64,
}

impl Default for CellTypes {
    /// Off.
    fn default() -> CellTypes {
        CellTypes {
            types: 1,
            enter: 1.25,
            leave: 1.05,
            amount: 0.3,
            seed: 0,
        }
    }
}

impl CellTypes {
    /// Two types with the default thresholds, type rules from `seed`.
    pub fn two(seed: u64) -> CellTypes {
        CellTypes {
            types: 2,
            seed,
            ..CellTypes::default()
        }
    }

    /// Types in use, 1 to [`MAX_TYPES`].
    pub fn count(&self) -> u32 {
        self.types.clamp(1, MAX_TYPES)
    }
}

/// The slots of a world with cell types: each of `slots` (and its
/// `cohort_of`) repeated once per type, cohort-major, type `t` > 0's rule
/// mutated from type 0's (reproducibly from `types.seed` and the slot).
/// Every slot keeps its `cohorts` (the shader maps a particle to its cohort
/// with it, then adds the type).
pub fn expand(
    slots: &[SimulationConfig],
    cohort_of: &[f32],
    types: &CellTypes,
) -> (Vec<SimulationConfig>, Vec<f32>) {
    let t = types.count() as usize;
    if t == 1 {
        return (slots.to_vec(), cohort_of.to_vec());
    }
    let mut out = Vec::with_capacity(slots.len() * t);
    let mut cohorts = Vec::with_capacity(slots.len() * t);
    for (i, (slot, &c)) in slots.iter().zip(cohort_of).enumerate() {
        for k in 0..t {
            let mut s = slot.clone();
            if k > 0 {
                let mut rng = Rng::new(types.seed ^ ((i as u64) << 8) ^ k as u64);
                s.rule = mutate_rule(&slot.rule, types.amount, &mut rng);
            }
            out.push(s);
            cohorts.push(c);
        }
    }
    (out, cohorts)
}

/// A particle's next type from its current one and the ratio of its trail
/// to its ring's (the shader's rule, mirrored): type 0 becomes 1 at
/// `enter` or more, type 1 returns to 0 under `leave`.
pub fn next_type(current: u32, ratio: f32, types: &CellTypes) -> u32 {
    if types.count() < 2 {
        return 0;
    }
    match current {
        0 if ratio >= types.enter => 1,
        1 if ratio < types.leave => 0,
        t => t.min(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_type_is_upstream() {
        let p = crate::preset::find("Orchids").unwrap().saved.configs[0].clone();
        let slots = crate::slots::config_slots(&p);
        let cohort_of: Vec<f32> = (0..slots.len()).map(|i| i as f32).collect();
        let (s, c) = expand(&slots, &cohort_of, &CellTypes::default());
        assert_eq!(s, slots);
        assert_eq!(c, cohort_of);
        assert_eq!(next_type(0, 9.0, &CellTypes::default()), 0);
    }

    #[test]
    fn two_types_pair_every_slot() {
        let p = crate::preset::find("Orchids").unwrap().saved.configs[0].clone();
        let slots = crate::slots::config_slots(&p);
        let n = slots.len();
        let cohort_of: Vec<f32> = (0..n).map(|i| i as f32).collect();
        let types = CellTypes::two(7);
        let (s, c) = expand(&slots, &cohort_of, &types);
        assert_eq!(s.len(), 2 * n);
        for i in 0..n {
            // Same physics, same cohort, cohorts count unchanged.
            assert_eq!(s[2 * i].drag, s[2 * i + 1].drag);
            assert_eq!(s[2 * i].cohorts, p.cohorts);
            assert_eq!((c[2 * i], c[2 * i + 1]), (i as f32, i as f32));
            // Type 0 is the slot as it was; type 1 a mutant of it.
            assert_eq!(s[2 * i].rule, slots[i].rule);
            assert_ne!(s[2 * i + 1].rule, slots[i].rule);
        }
        // Reproducible, and each slot's mutant its own.
        assert_eq!(expand(&slots, &cohort_of, &types).0, s);
        assert_ne!(s[1].rule, s[3].rule);
    }

    #[test]
    fn types_switch_with_hysteresis() {
        let t = CellTypes::two(1);
        assert_eq!(next_type(0, 1.0, &t), 0);
        assert_eq!(next_type(0, 1.3, &t), 1);
        // Between the thresholds, each keeps its type.
        assert_eq!(next_type(0, 1.1, &t), 0);
        assert_eq!(next_type(1, 1.1, &t), 1);
        assert_eq!(next_type(1, 1.0, &t), 0);
        // A stale type past the count is clamped.
        assert_eq!(next_type(5, 1.1, &t), 1);
    }
}
