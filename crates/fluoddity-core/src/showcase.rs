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
    "Tangle",
    "Burbles2",
    "Medley5",
    "Eyes2",
    "Pseudocrystal",
    "NegativeSpace2",
    "Asteroids",
    "Rippler",
    "Brittlestar",
];

/// Big single organisms that evolve slowly: upstream's (scored as
/// organisms: NegativeSpace 0.81, Burbles 0.94, Blanket 0.95, Barcode
/// 0.98), then the finder's (Found: Caterpillars and the giants search,
/// all 0.8 or more). The owner asked for them by name ("big single slow
/// evolving creatures"); they get longer slots ([`slot`]).
pub const GIANTS: &[&str] = &[
    "NegativeSpace",
    "Burbles",
    "Blanket",
    "Barcode",
    "Medusa3",
    "Branes4",
    "Brittlestar",
    "Caterpillars",
    "Chambers",
    "Membranes",
    "Mycelium",
    "Reef",
    "Trefoil",
    "Manta",
];

/// The showcase pool among `presets`: every Found and Classics preset (not
/// the simple ones), then the favourites, the strong ones and the giants
/// that are there, as indices.
pub fn pool(presets: &[Preset]) -> Vec<usize> {
    let named = |names: &[&str]| -> Vec<usize> {
        names
            .iter()
            .filter_map(|n| presets.iter().position(|p| p.name.eq_ignore_ascii_case(n)))
            .collect()
    };
    let mut pool: Vec<usize> = (0..presets.len())
        .filter(|&i| matches!(presets[i].category.as_str(), "Found" | "Classics"))
        .filter(|&i| !crate::preset::is_simple(&presets[i]))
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

/// Worlds that flash at full pace, and the most physics steps a second
/// each may run: their bodies pulse 3.5-6 times a second, bright and large,
/// past the photosensitive flash threshold (more than three flashes a
/// second over a quarter of a third of the screen; WCAG's general flash
/// rule, measured on every world at 60 fps, 2026-12-20). At Calm's 180 a
/// second most pass; the rest run at 120, one at 60. Multiples of 60, so
/// every frame rate offered takes a whole number of steps a frame.
pub const PACED: &[(&str, u32)] = &[
    ("Ammonites", 180),
    ("BlueHydras", 180),
    ("Brittlestar", 180),
    ("Buttons", 180),
    ("Caterpillars", 180),
    ("CrystalSuns", 180),
    ("Diatoms", 180),
    ("FlowerJellies", 180),
    ("Jellyshells", 180),
    ("Limbs", 180),
    ("Medley", 180),
    ("Membranes", 180),
    ("Nautili", 180),
    ("PlanktonBloom", 180),
    ("Puffballs", 180),
    ("Rainbows", 180),
    ("ReactionConfusion", 180),
    ("Spawning", 180),
    ("SpinyWiggles", 180),
    ("StarMenagerie", 180),
    ("Sunbursts", 180),
    ("Tentacles", 180),
    ("Trilobites", 180),
    ("Veinwork", 180),
    ("CrystalJellies", 120),
    ("Lace", 120),
    ("Leaves", 120),
    // The simple ones (measured when they came back, 2026-12-20).
    ("Halos", 180),
    ("NestedRings", 180),
    ("SeaStars", 180),
    ("SpiralColony", 180),
    ("Glyphy", 120),
    // 21 flashes a second at full pace, still failing at 120.
    ("RubberBands", 60),
];

/// Worlds kept out of evolution (Play "evolution" and the showcase's
/// chapters), though they stay in the Best: they cover the screen with one
/// pattern (a maze, a net of threads, rods) in which a birth cannot be
/// seen (the owner, 2026-12-20).
pub const NOT_EVOLVING: &[&str] = &["Circuits", "Millipedes", "Paperclips2"];

/// Whether `preset` can play evolving: enough lineages to compete
/// ([`crate::settings::EVOLUTION_LINEAGES`]) and not in [`NOT_EVOLVING`].
pub fn evolves(preset: &Preset) -> bool {
    crate::settings::lineages(preset) >= crate::settings::EVOLUTION_LINEAGES
        && !NOT_EVOLVING
            .iter()
            .any(|n| n.eq_ignore_ascii_case(&preset.name))
}

/// Physics steps a frame for `preset` at `fps`: `steps` (the speed
/// setting's), but no more than its pace allows ([`PACED`]).
pub fn steps_for(preset: &Preset, steps: u32, fps: u32) -> u32 {
    PACED
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(&preset.name))
        .map_or(steps, |&(_, most)| steps.min((most / fps.max(1)).max(1)))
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
    fn some_worlds_do_not_evolve() {
        let presets = crate::preset::shipped();
        for n in NOT_EVOLVING {
            let p = presets
                .iter()
                .find(|p| p.name == *n)
                .unwrap_or_else(|| panic!("{n}"));
            assert!(!evolves(p), "{n}");
        }
        let hippos = presets
            .iter()
            .find(|p| p.name == "HungryHungryHippos")
            .unwrap();
        assert!(evolves(hippos));
    }

    #[test]
    fn flashing_worlds_are_paced() {
        let presets = crate::preset::shipped();
        for (name, most) in PACED {
            assert!(
                presets.iter().any(|p| p.name == *name),
                "{name} is not shipped"
            );
            for fps in crate::settings::FPS_CHOICES {
                assert_eq!(most % fps, 0, "{name}: {most} at {fps} fps");
            }
        }
        let find = |n: &str| presets.iter().find(|p| p.name == n).unwrap();
        // Normal at 60 fps is 5 steps a frame; Calm 3.
        assert_eq!(steps_for(find("FlowerJellies"), 5, 60), 3);
        assert_eq!(steps_for(find("FlowerJellies"), 10, 30), 6);
        assert_eq!(steps_for(find("FlowerJellies"), 3, 60), 3);
        assert_eq!(steps_for(find("Lace"), 5, 60), 2);
        assert_eq!(steps_for(find("Lace"), 20, 15), 8);
        assert_eq!(steps_for(find("Orchids"), 8, 60), 8);
    }

    #[test]
    fn the_pool_is_the_finds_and_the_favourites() {
        let presets = crate::preset::shipped();
        let pool = pool(&presets);
        let whole = |p: &Preset| {
            matches!(p.category.as_str(), "Found" | "Classics") && !crate::preset::is_simple(p)
        };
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
