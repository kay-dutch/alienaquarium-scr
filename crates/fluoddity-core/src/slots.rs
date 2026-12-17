//! The config buffer's slots: Fluoddity-Web's `particleSystem/configSlots.ts`,
//! studio layout (one slot per cohort).
//!
//! Every slot is a copy of the parent, with trail weight 1 (alone, a
//! population behaves the same at any weight, and the weight could only
//! cost precision). `cohortRules.wgsl` then mutates each slot's rule for
//! its cohort, in place, on the GPU.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_slot_per_cohort() {
        let mut parent = crate::preset::find("Starcrossed").unwrap().saved.configs[0].clone();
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
