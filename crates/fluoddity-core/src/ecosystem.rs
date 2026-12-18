//! Ecosystems: species from several presets in one world.
//!
//! Every physics setting is per slot, so species keep their own rules,
//! speeds and senses; they meet through the one trail field all of them
//! write and read. The world itself (trail persistence and diffusion, the
//! boundary) is the first species': it leads. Each species gets about an
//! even share of the particles (`slots::even_copies`), so a one-cohort
//! giant is not drowned by a sixteen-cohort zoo.

use crate::config::SimulationConfig;
use crate::preset::Preset;
use crate::slots::{cohort_slot_count, even_copies};

/// The species of a world led by `lead` with `others` in it: each config
/// and the copies of its cohorts' slots (alone: one, upstream's layout).
pub fn species(lead: &Preset, others: &[&Preset]) -> Vec<(SimulationConfig, usize)> {
    let configs: Vec<&SimulationConfig> = std::iter::once(lead)
        .chain(others.iter().copied())
        .map(|p| &p.saved.configs[0])
        .collect();
    if configs.len() == 1 {
        return vec![(configs[0].clone(), 1)];
    }
    let cohorts: Vec<usize> = configs.iter().map(|c| cohort_slot_count(c)).collect();
    configs
        .into_iter()
        .cloned()
        .zip(even_copies(&cohorts))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alone_or_shared_evenly() {
        let a = crate::preset::find("Chambers").unwrap();
        let b = crate::preset::find("Comets").unwrap();
        assert_eq!(species(&a, &[]), vec![(a.saved.configs[0].clone(), 1)]);
        let s = species(&a, &[&b]);
        assert_eq!(s.len(), 2);
        let slots = |i: usize| cohort_slot_count(&s[i].0) * s[i].1;
        // About half the budget each (one cohort copied, the other's
        // cohorts as they come).
        assert!(slots(0) >= 15 && slots(0) <= 20, "{}", slots(0));
        assert!(slots(1) >= cohort_slot_count(&b.saved.configs[0]).min(20));
    }
}
