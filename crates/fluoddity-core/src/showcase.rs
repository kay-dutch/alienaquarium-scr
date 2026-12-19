//! The showcase: which presets the screensaver plays, in what order, and
//! how one gives way to the next.
//!
//! The pool is the creature finder's finds (category Found), aphid91's
//! showcase (Classics) and the owner's favourites among Fluoddity-Web's
//! presets: big organisms with rich
//! detail, not small things in rows (`research_notes/creatures/` has the
//! tiers and the reasons). It plays shuffled, a few minutes each; every
//! preset starts from its initial conditions, so its world visibly grows,
//! and the change fades through black.

use std::time::Duration;

use crate::preset::Preset;
use crate::search::Rng;

/// The owner's favourites among upstream's presets (the A+ tier): also
/// the creature finder's default parents.
pub const FAVOURITES: &[&str] = &[
    "Orchids",
    "Stars",
    "Stars3",
    "NegativeSpace",
    "Cellularity",
    "Tension",
    "Ecosystem3",
    "Flowers2",
    "Nodules3",
    "Krill",
    "Rhombus",
];

/// Strong showcase presets among upstream's (the A tier).
pub const STRONG: &[&str] = &[
    "Diversity",
    "Diversity2",
    "Armas",
    "Medusa2",
    "Medusa5",
    "Stars2",
    "Paperclips2",
    "Watchers",
    "Shrimp",
    "Ladders",
    "Branes3",
    "Eggs",
    "Tangle",
    "Burbles2",
    "Medley5",
    "Eyes2",
    "Pseudocrystal",
    "NegativeSpace2",
    "Asteroids",
    "Rippler",
    "Brittlestar",
    "Dumbells",
];

/// Big single organisms that evolve slowly: upstream's (scored as
/// organisms: NegativeSpace 0.81, Burbles 0.94, Blanket 0.95, Barcode
/// 0.98), then the finder's (Found: Caterpillars and the giants search,
/// all 0.8 or more). The owner asked for them by name ("big single slow
/// evolving creatures"); they get longer slots ([`slot`]).
pub const GIANTS: &[&str] = &[
    "NegativeSpace",
    "Cellularity",
    "Tension",
    "Burbles",
    "Teeth",
    "Blanket",
    "Barcode",
    "Medusa3",
    "Branes4",
    "Tubeworm",
    "Brittlestar",
    "Viscous",
    "Dumbells",
    "Caterpillars",
    "Chambers",
    "Membranes",
    "Knitwork",
    "Mycelium",
    "Reef",
    "Trefoil",
    "Kelp",
    "Ribbon",
    "Anemone",
    "Embryo",
    "Ouroboros",
    "Spokes",
    "Lattice",
    "Corona",
    "Manta",
    "Threads",
];

/// The showcase pool among `presets`: every Found and Classics preset, then
/// the favourites, the strong ones and the giants that are there, as
/// indices.
pub fn pool(presets: &[Preset]) -> Vec<usize> {
    let named = |names: &[&str]| -> Vec<usize> {
        names
            .iter()
            .filter_map(|n| presets.iter().position(|p| p.name.eq_ignore_ascii_case(n)))
            .collect()
    };
    let mut pool: Vec<usize> = (0..presets.len())
        .filter(|&i| matches!(presets[i].category.as_str(), "Found" | "Classics"))
        .collect();
    for i in named(FAVOURITES)
        .into_iter()
        .chain(named(STRONG))
        .chain(named(GIANTS))
    {
        if !pool.contains(&i) {
            pool.push(i);
        }
    }
    pool
}

/// `items` in a random order from `seed` (Fisher-Yates).
pub fn shuffled<T>(mut items: Vec<T>, seed: u64) -> Vec<T> {
    let mut rng = Rng::new(seed);
    for i in (1..items.len()).rev() {
        items.swap(i, rng.below(i + 1));
    }
    items
}

/// How long `preset` plays, from the base slot length: twice as long for
/// a giant (one organism changes slowly; it needs minutes, not seconds).
pub fn slot(preset: &Preset, base: Duration) -> Duration {
    if GIANTS.iter().any(|g| g.eq_ignore_ascii_case(&preset.name)) {
        base * 2
    } else {
        base
    }
}

/// How bright a preset shows at `elapsed` into its slot: rising from black
/// over `fade` at the start, and, when it has a slot length (`interval`),
/// falling to black over `fade` at the end.
pub fn fade(elapsed: Duration, interval: Option<Duration>, fade: Duration) -> f32 {
    let fade_s = fade.as_secs_f32().max(1e-3);
    let rising = (elapsed.as_secs_f32() / fade_s).min(1.0);
    let falling = interval.map_or(1.0, |i| {
        (i.saturating_sub(elapsed).as_secs_f32() / fade_s).clamp(0.0, 1.0)
    });
    rising.min(falling)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pool_is_the_finds_and_the_favourites() {
        let presets = crate::preset::shipped();
        let pool = pool(&presets);
        let whole = |p: &Preset| matches!(p.category.as_str(), "Found" | "Classics");
        let found = presets.iter().filter(|p| whole(p)).count();
        // The lists overlap (a favourite can be a giant, a giant can be a
        // find): count distinct, not Found.
        let mut named: Vec<&str> = FAVOURITES
            .iter()
            .chain(STRONG)
            .chain(GIANTS)
            .copied()
            .filter(|n| presets.iter().any(|p| p.name == *n && !whole(p)))
            .collect();
        named.sort_unstable();
        named.dedup();
        assert_eq!(pool.len(), found + named.len());
        // Every name in the lists exists (a typo would drop a preset).
        for n in FAVOURITES.iter().chain(STRONG).chain(GIANTS) {
            assert!(presets.iter().any(|p| p.name == *n), "{n}");
        }
        // No upstream preset the owner's tiers dropped.
        for n in ["Salmon", "Q-tips", "TheWeave", "Hotdogs2"] {
            assert!(pool.iter().all(|&i| presets[i].name != n), "{n}");
        }
    }

    #[test]
    fn giants_play_longer() {
        let base = Duration::from_secs(180);
        let giant = crate::preset::find("Burbles").unwrap();
        let zoo = crate::preset::find("Orchids").unwrap();
        assert_eq!(slot(&giant, base), base * 2);
        assert_eq!(slot(&zoo, base), base);
    }

    #[test]
    fn shuffles_are_permutations_and_seeded() {
        let a = shuffled((0..50).collect::<Vec<_>>(), 7);
        let b = shuffled((0..50).collect::<Vec<_>>(), 7);
        let c = shuffled((0..50).collect::<Vec<_>>(), 8);
        assert_eq!(a, b);
        assert_ne!(a, c);
        let mut sorted = a.clone();
        sorted.sort();
        assert_eq!(sorted, (0..50).collect::<Vec<_>>());
        assert_ne!(a, (0..50).collect::<Vec<_>>());
    }

    #[test]
    fn fades_in_and_out() {
        let s = Duration::from_secs_f32;
        let slot = Some(s(180.0));
        let f = s(2.0);
        assert_eq!(fade(s(0.0), slot, f), 0.0);
        assert!((fade(s(1.0), slot, f) - 0.5).abs() < 1e-6);
        assert_eq!(fade(s(90.0), slot, f), 1.0);
        assert!((fade(s(179.0), slot, f) - 0.5).abs() < 1e-5);
        assert_eq!(fade(s(181.0), slot, f), 0.0);
        // One preset, no slot: it only fades in.
        assert_eq!(fade(s(1000.0), None, f), 1.0);
    }
}
