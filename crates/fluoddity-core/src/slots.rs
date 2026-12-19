//! The config buffer's slots: Fluoddity-Web's `particleSystem/configSlots.ts`,
//! studio layout (one slot per cohort).
//!
//! Every slot is a copy of the parent, with trail weight 1 (alone, a
//! population behaves the same at any weight, and the weight could only
//! cost precision). `cohortRules.wgsl` then mutates each slot's rule for
//! its cohort, in place, on the GPU.
//!
//! Ours: several species in one world ([`world_slots`]). Each species'
//! slots follow the one before's, every slot counting all of them as the
//! world's cohorts (particles find their slot by their index among all);
//! each slot carries its cohort within its own species, which the bake
//! mutates by, so a species' cohorts get the rules they get alone. A
//! species may fill several slots per cohort (copies, the same rule): its
//! share of the particles.

use crate::config::SimulationConfig;

/// The most slots a config may take.
pub const MAX_COHORT_SLOTS: i32 = 4096;

/// Slots one config's cohorts occupy, at least one (`cohortSlotCount`).
pub fn cohort_slot_count(config: &SimulationConfig) -> usize {
    config.cohorts.clamp(1, MAX_COHORT_SLOTS) as usize
}

/// The slots for `parent` (`configSlots(configs, perCohort = true)`).
pub fn config_slots(parent: &SimulationConfig) -> Vec<SimulationConfig> {
    let slot = SimulationConfig {
        trail_weight: 1.0,
        ..parent.clone()
    };
    vec![slot; cohort_slot_count(parent)]
}

/// Slots a world of several species should come to at most: the colour
/// table's length (`SWATCH_COUNT`), past which slots share a colour.
pub const SPECIES_SLOT_BUDGET: usize = 40;

/// How many copies of each cohort's slot each species gets so that every
/// species has about an even share of [`SPECIES_SLOT_BUDGET`] (one at
/// least): `cohorts` per species.
pub fn even_copies(cohorts: &[usize]) -> Vec<usize> {
    let share = SPECIES_SLOT_BUDGET / cohorts.len().max(1);
    cohorts.iter().map(|&c| (share / c.max(1)).max(1)).collect()
}

/// The slots of a world of `species` (parent config, copies per cohort),
/// the first species' first; and each slot's cohort within its species.
pub fn world_slots(species: &[(&SimulationConfig, usize)]) -> (Vec<SimulationConfig>, Vec<f32>) {
    let mut slots = Vec::new();
    let mut cohort_of = Vec::new();
    for &(parent, copies) in species {
        for cohort in 0..cohort_slot_count(parent) {
            for _ in 0..copies.max(1) {
                slots.push(SimulationConfig {
                    trail_weight: 1.0,
                    ..parent.clone()
                });
                cohort_of.push(cohort as f32);
            }
        }
    }
    let total = slots.len().min(MAX_COHORT_SLOTS as usize);
    slots.truncate(total);
    cohort_of.truncate(total);
    if species.len() > 1 || species.iter().any(|s| s.1 > 1) {
        for slot in &mut slots {
            slot.cohorts = total as i32;
        }
    }
    (slots, cohort_of)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_species_is_the_studio_layout() {
        let parent =
            crate::preset::parse(include_str!("../fixtures/Starcrossed.json"), "Starcrossed")
                .unwrap()
                .configs[0]
                .clone();
        let (slots, cohort_of) = world_slots(&[(&parent, 1)]);
        assert_eq!(slots, config_slots(&parent));
        let n = slots.len();
        assert_eq!(cohort_of, (0..n).map(|i| i as f32).collect::<Vec<_>>());
    }

    #[test]
    fn species_follow_each_other_with_their_own_cohorts() {
        let mut a =
            crate::preset::parse(include_str!("../fixtures/Starcrossed.json"), "Starcrossed")
                .unwrap()
                .configs[0]
                .clone();
        let mut b = a.clone();
        a.cohorts = 2;
        b.cohorts = 3;
        b.drag = 0.5;
        let (slots, cohort_of) = world_slots(&[(&a, 3), (&b, 1)]);
        assert_eq!(slots.len(), 9);
        // Copies of a cohort share it; b's cohorts count from 0.
        assert_eq!(cohort_of, [0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0, 2.0]);
        assert!(slots[..6].iter().all(|s| s.drag == a.drag));
        assert!(slots[6..].iter().all(|s| s.drag == 0.5));
        // Every slot counts all the world's cohorts.
        assert!(
            slots
                .iter()
                .all(|s| s.cohorts == 9 && s.trail_weight == 1.0)
        );
    }

    #[test]
    fn even_copies_share_the_budget() {
        assert_eq!(even_copies(&[1, 16]), [20, 1]);
        assert_eq!(even_copies(&[4, 5]), [5, 4]);
        assert_eq!(even_copies(&[30, 64]), [1, 1]);
        assert_eq!(even_copies(&[1]), [40]);
    }

    #[test]
    fn one_slot_per_cohort() {
        let mut parent =
            crate::preset::parse(include_str!("../fixtures/Starcrossed.json"), "Starcrossed")
                .unwrap()
                .configs[0]
                .clone();
        parent.trail_weight = -3.0;
        for (cohorts, slots) in [(-2, 1), (0, 1), (1, 1), (7, 7), (64, 64), (5000, 4096)] {
            parent.cohorts = cohorts;
            let s = config_slots(&parent);
            assert_eq!(s.len(), slots);
            assert!(
                s.iter()
                    .all(|c| c.trail_weight == 1.0 && c.cohorts == cohorts)
            );
        }
    }
}
