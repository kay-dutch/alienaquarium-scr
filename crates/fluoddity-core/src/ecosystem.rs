//! Ecosystems: species from several presets in one world.
//!
//! Every physics setting is per slot, so species keep their own rules,
//! speeds and senses; they meet through the one trail field all of them
//! write and read. The world itself (trail persistence and diffusion, the
//! boundary) is the first species': it leads. Each species gets about an
//! even share of the particles (`slots::even_copies`), so a one-cohort
//! giant is not drowned by a sixteen-cohort zoo.
//!
//! A preset's species are its configs (upstream's format has a list; every
//! upstream preset has one), so an ecosystem is a preset too ([`pair`]).
//! Species keep their own colouring: turning the later ones' hues round
//! the circle was tried and dropped (they read apart by their forms
//! already, and a repeating animal palette brings the same colours back
//! half a turn on).

use crate::config::SimulationConfig;
use crate::preset::{Preset, SavedConfig};
use crate::slots::{cohort_slot_count, even_copies};

/// The species of a world led by `lead` with `others` in it: every config
/// of each, and the copies of its cohorts' slots (alone: one,
/// upstream's layout).
pub fn species(lead: &Preset, others: &[&Preset]) -> Vec<(SimulationConfig, usize)> {
    let configs: Vec<&SimulationConfig> = std::iter::once(lead)
        .chain(others.iter().copied())
        .flat_map(|p| &p.saved.configs)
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

/// An ecosystem preset: `lead`'s world with `lead`'s and `other`'s
/// species.
pub fn pair(lead: &Preset, other: &Preset) -> SavedConfig {
    let mut saved = lead.saved.clone();
    saved.configs.extend(other.saved.configs.iter().cloned());
    saved.notes = format!(
        "An ecosystem: {} ({}) with {} ({}).",
        lead.name, lead.category, other.name, other.category
    );
    saved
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
        // Each species as it is alone.
        assert_eq!(s[0].0, a.saved.configs[0]);
        assert_eq!(s[1].0, b.saved.configs[0]);
    }

    #[test]
    fn a_pair_is_a_preset_of_both() {
        let a = crate::preset::find("Mycelium").unwrap();
        let b = crate::preset::find("Mandalas").unwrap();
        let saved = pair(&a, &b);
        assert_eq!(saved.world, a.saved.world);
        assert_eq!(
            saved.configs,
            [a.saved.configs[0].clone(), b.saved.configs[0].clone()]
        );
        // It reads back, and is the same world as `a` with `b`.
        let json = serde_json::to_string(&crate::preset::to_document(&saved)).unwrap();
        let back = crate::preset::parse(&json, "pair").unwrap();
        assert_eq!(back, saved);
        let p = Preset {
            category: "Found".into(),
            name: "pair".into(),
            saved,
        };
        assert_eq!(species(&p, &[]), species(&a, &[&b]));
    }
}
