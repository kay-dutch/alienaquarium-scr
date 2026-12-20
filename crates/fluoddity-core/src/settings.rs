//! User settings, kept between runs in a small TOML file (Matrix Dreams's
//! pattern: every field has a default, unknown keys are ignored, `version`
//! records the layout for migrations later).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::preset::Preset;

/// The settings file's layout version.
pub const VERSION: u32 = 1;

/// The frame rates offered.
pub const FPS_CHOICES: [u32; 3] = [15, 30, 60];

/// What the dialogs call a frame rate choice.
pub fn fps_label(fps: u32) -> String {
    format!("{fps} fps")
}

/// The minutes per world offered.
pub const INTERVAL_CHOICES: [u32; 5] = [1, 2, 3, 5, 10];

/// The colours worlds are drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaletteChoice {
    /// An animal's colouring, a fresh one per world.
    Animal,
    /// Ten shades of hues anywhere, a fresh set per world.
    Random,
    /// "Less random": ten related shades of one random hue, sometimes with
    /// an accent, a fresh set per world.
    #[serde(rename = "less-random")]
    LessRandom,
    /// Less random shades that follow the local time of day: fresh in the
    /// morning, anything by day, warm in the evening, deep and calm at
    /// night.
    #[serde(rename = "time-of-day")]
    TimeOfDay,
    /// Upstream's colour wheel.
    Rainbow,
}

/// Where the framing puts the bodies (`crate::framing`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FramingChoice {
    /// On the thirds of the rising diagonal: bright.
    Rising,
    /// On the thirds of the falling diagonal: sombre.
    Falling,
    /// On any of the thirds.
    Thirds,
    /// Not moved.
    Off,
}

/// How fast the worlds live.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeedChoice {
    /// 180 physics steps a second (3 a frame at 60 frames).
    Calm,
    /// 300 (upstream's pace: 5 steps a frame at about 60 frames).
    Normal,
    /// 480 (8 a frame at 60).
    Lively,
}

impl SpeedChoice {
    /// Physics steps a second.
    pub fn steps_per_second(self) -> u32 {
        match self {
            // Multiples of 60: a whole number of steps a frame at every
            // rate offered (15, 30, 60), so the pace is the same at each
            // (200 and 450 were not: Calm ran 180, 210 or 195 a second).
            SpeedChoice::Calm => 180,
            SpeedChoice::Normal => 300,
            SpeedChoice::Lively => 480,
        }
    }
}

/// How big the creatures show: the simulation's resolution, in screen
/// points per texel (the particle count follows, at upstream's density, so
/// a finer world has more and smaller creatures and costs more).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SizeChoice {
    /// 3 points a texel.
    Large,
    /// 2.
    Normal,
    /// 1.5.
    Fine,
}

impl SizeChoice {
    /// Screen points per simulation texel.
    pub fn points_per_texel(self) -> f64 {
        match self {
            SizeChoice::Large => 3.0,
            SizeChoice::Normal => 2.0,
            SizeChoice::Fine => 1.5,
        }
    }
}

/// How the creatures are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LookChoice {
    /// Upstream's glow.
    Glow,
    /// Bodies' edges lit as skins, their insides dimmed.
    Membranes,
}

/// Lineages a world needs to evolve (`Play::Evolution`).
pub const EVOLUTION_LINEAGES: usize = 8;

/// Where the showcase's evolution chapters fall in its tour: the 4th and
/// the 16th world (a demo shows a birth early, and again later), for the
/// other playlists' order (`Play::chapters`).
pub const CHAPTERS: [usize; 2] = [3, 15];

/// The showcase's chapters come after this many of its pairs (a Best world
/// and its mutant): after the 2nd and the 8th, the 5th and the 18th world.
pub const CHAPTER_AFTER_PAIRS: [usize; 2] = [2, 8];

/// What plays, in order, and which of its places are evolution chapters.
#[derive(Debug, Clone, PartialEq)]
pub struct Playlist {
    /// The worlds in playing order (a live mutant is a world of its own).
    pub presets: Vec<Preset>,
    /// Places in `presets` that evolve (`Show`'s chapters).
    pub chapters: Vec<usize>,
}

/// The world `preset` was bred from by mutation alone, its lineage's root
/// ("Lineage: Watchers → s10-0006 (mutant)." names Watchers), if it is a
/// find of that kind (not a fresh rule, not an ecosystem's pair).
fn mutant_of(preset: &Preset) -> Option<&str> {
    let lineage = preset.saved.notes.split("Lineage:").nth(1)?;
    let mut steps = lineage.split('\u{2192}');
    let root = steps.next()?.trim();
    let mut any = false;
    for step in steps {
        if !step.trim().trim_end_matches('.').ends_with("(mutant)") {
            return None;
        }
        any = true;
    }
    (any && !root.contains('+')).then_some(root)
}

/// A mutant of `parent`, bred now (`search::candidate`): its name, its
/// caption's bracket "mutant".
fn live_mutant(parent: &Preset, rng: &mut crate::search::Rng) -> Preset {
    let mut saved = crate::search::candidate(parent, crate::search::Kind::Variant, rng);
    saved.notes = format!(
        "A live mutant of {}. Lineage: {} \u{2192} mutant.",
        parent.name, parent.name
    );
    Preset {
        category: parent.category.clone(),
        name: parent.name.clone(),
        saved,
    }
}

/// The lineages of `preset`'s world: its cohorts, all species counted.
fn lineages(preset: &Preset) -> usize {
    preset
        .saved
        .configs
        .iter()
        .map(crate::slots::cohort_slot_count)
        .sum()
}

/// What plays, as the `play` setting names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Play {
    /// The best: the finds, the favourites and the giants, shuffled, each
    /// for the interval.
    Best,
    /// The showcase: every preset as a quick tour, 10-12 seconds each, the
    /// best first, each followed by a live variant of it, with evolution
    /// chapters on the way ([`Play::playlist`]).
    Showcase,
    /// The best's zoos (eight lineages or more), each evolving for its
    /// slot.
    Evolution,
    /// The big single organisms, shuffled.
    Giants,
    /// The creature finder's finds, shuffled.
    Finds,
    /// The simple ones (`presets/Simple/`, kept apart from the rest),
    /// shuffled.
    Simple,
    /// Every preset, shuffled.
    All,
    /// One preset, without end (its name).
    One(String),
}

impl Play {
    /// The `play` setting read: a collection's name or a preset's (any
    /// case); anything else is the showcase.
    pub fn parse(play: &str, presets: &[Preset]) -> Play {
        match play.to_ascii_lowercase().as_str() {
            "best" | "" => Play::Best,
            "showcase" => Play::Showcase,
            "evolution" => Play::Evolution,
            "giants" => Play::Giants,
            "finds" => Play::Finds,
            "simple" => Play::Simple,
            "all" => Play::All,
            _ => presets
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(play))
                .map_or(Play::Best, |p| Play::One(p.name.clone())),
        }
    }

    /// The setting's text for this.
    pub fn name(&self) -> &str {
        match self {
            Play::Best => "best",
            Play::Showcase => "showcase",
            Play::Evolution => "evolution",
            Play::Giants => "giants",
            Play::Finds => "finds",
            Play::Simple => "simple",
            Play::All => "all",
            Play::One(name) => name,
        }
    }

    /// The presets it plays, as indices into `presets`, before shuffling.
    pub fn pool(&self, presets: &[Preset]) -> Vec<usize> {
        let named = |names: &[&str]| -> Vec<usize> {
            names
                .iter()
                .filter_map(|n| presets.iter().position(|p| p.name.eq_ignore_ascii_case(n)))
                .collect()
        };
        match self {
            Play::Best => crate::showcase::pool(presets),
            Play::Evolution => crate::showcase::pool(presets)
                .into_iter()
                .filter(|&i| lineages(&presets[i]) >= EVOLUTION_LINEAGES)
                .collect(),
            Play::Giants => named(crate::showcase::GIANTS),
            Play::Finds => (0..presets.len())
                .filter(|&i| {
                    presets[i].category == "Found" && !crate::preset::is_simple(&presets[i])
                })
                .collect(),
            Play::Simple => (0..presets.len())
                .filter(|&i| crate::preset::is_simple(&presets[i]))
                .collect(),
            Play::All => (0..presets.len()).collect(),
            Play::Showcase => (0..presets.len())
                .filter(|&i| !crate::preset::is_simple(&presets[i]))
                .collect(),
            Play::One(name) => named(&[name.as_str()]),
        }
    }

    /// The order it plays in, from `seed`: one preset as it is; the
    /// showcase the best shuffled, then the rest shuffled, with a zoo that
    /// can evolve moved to each of [`CHAPTERS`]; the others shuffled.
    pub fn order(&self, presets: &[Preset], seed: u64) -> Vec<usize> {
        use crate::showcase::shuffled;
        match self {
            Play::One(_) => self.pool(presets),
            Play::Showcase => {
                let best = Play::Best.pool(presets);
                let rest = (0..presets.len())
                    .filter(|&i| !best.contains(&i) && !crate::preset::is_simple(&presets[i]))
                    .collect();
                let mut order = shuffled(best, seed);
                order.extend(shuffled(rest, seed.wrapping_add(1)));
                // The evolution chapters: the next zoo from each place on
                // is brought forward to it.
                let zoo = |i: usize| lineages(&presets[i]) >= EVOLUTION_LINEAGES;
                for at in CHAPTERS {
                    if let Some(from) = (at..order.len()).find(|&k| zoo(order[k])) {
                        order.swap(at, from);
                    }
                }
                order
            }
            _ => shuffled(self.pool(presets), seed),
        }
    }

    /// What plays and in what order, from `seed`. The showcase: each Best
    /// world followed by a mutant bred from it, live (the search's
    /// mutation, from `seed`: a take can be made again), with two zoos of
    /// the Best evolving alone after [`CHAPTER_AFTER_PAIRS`] pairs, then
    /// everything else shuffled. The others: [`Play::order`]'s worlds.
    pub fn playlist(&self, presets: &[Preset], seed: u64) -> Playlist {
        use crate::showcase::shuffled;
        if *self != Play::Showcase {
            let order = self.order(presets, seed);
            return Playlist {
                chapters: self.chapters(&order, presets),
                presets: order.iter().map(|&i| presets[i].clone()).collect(),
            };
        }
        let best_pool = Play::Best.pool(presets);
        let rest: Vec<usize> = (0..presets.len())
            .filter(|&i| !best_pool.contains(&i) && !crate::preset::is_simple(&presets[i]))
            .collect();
        let mut best = shuffled(best_pool, seed);
        let zoo = |i: usize| lineages(&presets[i]) >= EVOLUTION_LINEAGES;
        // The chapters' zoos: the first two of the Best, out of the pairs.
        let mut zoos = Vec::new();
        while zoos.len() < CHAPTER_AFTER_PAIRS.len() {
            let Some(k) = best.iter().position(|&i| zoo(i)) else {
                break;
            };
            zoos.push(best.remove(k));
        }
        let mut playlist = Playlist {
            presets: Vec::new(),
            chapters: Vec::new(),
        };
        let mut rng = crate::search::Rng::new(seed ^ 0x6d75_7461_6e74);
        // A Best world with kept mutants among the Best (finds bred from
        // it by mutation alone) is paired with one of them, which then
        // does not play again on its own; the others pair with a live one.
        // A world is a partner or leads a pair, never both (lineages chain:
        // Blanket -> Ribbon -> Ouroboros).
        let mut partner = std::collections::HashMap::new();
        let mut used = std::collections::HashSet::new();
        for &i in &best {
            if used.contains(&i) {
                continue;
            }
            let kept: Vec<usize> = best
                .iter()
                .copied()
                .filter(|&k| k != i && !used.contains(&k) && !partner.contains_key(&k))
                .filter(|&k| mutant_of(&presets[k]) == Some(presets[i].name.as_str()))
                .collect();
            if !kept.is_empty() {
                let k = kept[rng.below(kept.len())];
                partner.insert(i, k);
                used.insert(k);
            }
        }
        best.retain(|i| !used.contains(i));
        for (n, &i) in best.iter().enumerate() {
            if let Some(c) = CHAPTER_AFTER_PAIRS.iter().position(|&after| after == n)
                && let Some(&z) = zoos.get(c)
            {
                playlist.chapters.push(playlist.presets.len());
                playlist.presets.push(presets[z].clone());
            }
            playlist.presets.push(presets[i].clone());
            playlist.presets.push(match partner.get(&i) {
                Some(&k) => presets[k].clone(),
                None => live_mutant(&presets[i], &mut rng),
            });
        }
        playlist.presets.extend(
            shuffled(rest, seed.wrapping_add(1))
                .iter()
                .map(|&i| presets[i].clone()),
        );
        playlist
    }

    /// The places in `order` (as [`Play::order`] made it) whose worlds
    /// evolve: the showcase's chapters (where a zoo could be placed);
    /// nothing elsewhere (Evolution evolves every world on its own).
    pub fn chapters(&self, order: &[usize], presets: &[Preset]) -> Vec<usize> {
        match self {
            Play::Showcase => CHAPTERS
                .into_iter()
                .filter(|&at| {
                    order
                        .get(at)
                        .is_some_and(|&i| lineages(&presets[i]) >= EVOLUTION_LINEAGES)
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Everything the settings dialog edits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Layout version of the file.
    pub version: u32,
    /// What plays: "evolution", "showcase" (a quick tour of all, the best
    /// first), "best", "simple", "giants", "finds", "all", or a preset's
    /// name (see [`Play`]).
    pub play: String,
    /// Minutes each world plays (giants twice as long).
    pub interval: u32,
    /// The colours worlds are drawn in.
    pub palette: PaletteChoice,
    /// Where the framing puts the bodies.
    pub framing: FramingChoice,
    /// How the creatures are drawn.
    pub look: LookChoice,
    /// How fast the worlds live (physics steps a second, whatever the
    /// frame rate).
    pub speed: SpeedChoice,
    /// How big the creatures show.
    pub size: SizeChoice,
    /// Captions: the name at the start, each world's as it begins.
    pub subtitles: bool,
    /// Frames a second: 15, 30 or 60. (A file from when Auto was offered,
    /// 0, reads as 60, the default: Auto was taken out again, the owner,
    /// 2026-12-19.)
    pub fps: u32,
    /// Which screens run it, counted left to right (then top to bottom)
    /// as the desktop lays them out; screens past the end of the list are
    /// on, and an empty list is every screen. At least one is on.
    pub monitors: Vec<bool>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: VERSION,
            play: "evolution".to_owned(),
            interval: 3,
            palette: PaletteChoice::LessRandom,
            framing: FramingChoice::Rising,
            look: LookChoice::Glow,
            speed: SpeedChoice::Normal,
            size: SizeChoice::Normal,
            subtitles: true,
            fps: 60,
            monitors: Vec::new(),
        }
    }
}

/// Which of `connected` screens (left to right) run it, for a `monitors`
/// list as in [`Settings::monitors`]: as ticked (screens past the list's
/// end on), but if none of them is, the first does.
pub fn screens_on(monitors: &[bool], connected: usize) -> Vec<bool> {
    let mut on: Vec<bool> = (0..connected)
        .map(|i| monitors.get(i).copied().unwrap_or(true))
        .collect();
    if !on.iter().any(|&o| o)
        && let Some(first) = on.first_mut()
    {
        *first = true;
    }
    on
}

/// Why settings could not be saved.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SettingsError {
    /// No settings directory could be determined on this system.
    #[error("no settings directory on this system")]
    NoDirectory,
    /// The file or its directory could not be written.
    #[error("could not write {path}: {source}")]
    Io {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
    /// The settings could not be encoded.
    #[error("could not encode settings: {0}")]
    Encode(#[from] toml::ser::Error),
}

impl Settings {
    /// Where the settings live: `~/Library/Application Support/AlienAquarium`
    /// on macOS (inside the screen saver host's container when the saver
    /// runs there), `%APPDATA%\AlienAquarium` on Windows,
    /// `$XDG_CONFIG_HOME/alien-aquarium` (or `~/.config/alien-aquarium`)
    /// elsewhere.
    pub fn path() -> Option<PathBuf> {
        let dir = if cfg!(target_os = "macos") {
            std::env::var_os("HOME").map(|h| {
                PathBuf::from(h)
                    .join("Library/Application Support")
                    .join("AlienAquarium")
            })
        } else if cfg!(windows) {
            std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("AlienAquarium"))
        } else {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
                .map(|c| c.join("alien-aquarium"))
        }?;
        Some(dir.join("settings.toml"))
    }

    /// Load the saved settings, or the defaults when there is no file. A
    /// file that cannot be read or parsed is logged and treated as absent.
    pub fn load() -> Self {
        match Self::path() {
            Some(path) => Self::load_from(&path),
            None => Self::default(),
        }
    }

    /// Load from a specific file (see [`Settings::load`]).
    pub fn load_from(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|e| {
                tracing::warn!(path = %path.display(), error = %e, "settings file is not valid; using defaults");
                Self::default()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "could not read settings; using defaults");
                Self::default()
            }
        }
    }

    /// Parse the TOML text of a settings file, normalised (see
    /// [`Settings::normalized`]).
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str::<Self>(text).map(Self::normalized)
    }

    /// A copy with impossible choices repaired, at the current layout
    /// version: the frame rate and interval to the nearest offered, at
    /// least one screen on.
    pub fn normalized(mut self) -> Self {
        self.version = VERSION;
        let nearest = |choices: &[u32], v: u32| {
            *choices
                .iter()
                .min_by_key(|&&c| c.abs_diff(v))
                .unwrap_or(&choices[0])
        };
        // Auto (0, offered for a day) reads as the default rate.
        if self.fps == 0 {
            self.fps = 60;
        }
        self.fps = nearest(&FPS_CHOICES, self.fps);
        self.interval = nearest(&INTERVAL_CHOICES, self.interval);
        if !self.monitors.is_empty() && !self.monitors.iter().any(|&on| on) {
            // Every screen off would be no screen saver at all.
            self.monitors[0] = true;
        }
        self
    }

    /// The kind of palette, none for the rainbow.
    pub fn palette_kind(&self) -> Option<crate::palette::Kind> {
        match self.palette {
            PaletteChoice::Animal => Some(crate::palette::Kind::Animal),
            PaletteChoice::Random => Some(crate::palette::Kind::Random),
            PaletteChoice::LessRandom => Some(crate::palette::Kind::Shades),
            PaletteChoice::TimeOfDay => Some(crate::palette::Kind::TimeOfDay),
            PaletteChoice::Rainbow => None,
        }
    }

    /// Physics steps a displayed frame at `fps`: the speed's steps a
    /// second, so the worlds live at the same pace whatever the frame rate
    /// (steps a frame, it doubled at 60 frames).
    pub fn steps_per_frame(&self, fps: u32) -> u32 {
        (f64::from(self.speed.steps_per_second()) / f64::from(fps.max(1)))
            .round()
            .max(1.0) as u32
    }

    /// Screen points per simulation texel.
    pub fn points_per_texel(&self) -> f64 {
        self.size.points_per_texel()
    }

    /// The framing's mood, none for no framing.
    pub fn mood(&self) -> Option<crate::framing::Mood> {
        match self.framing {
            FramingChoice::Rising => Some(crate::framing::Mood::Rising),
            FramingChoice::Falling => Some(crate::framing::Mood::Falling),
            FramingChoice::Thirds => Some(crate::framing::Mood::Even),
            FramingChoice::Off => None,
        }
    }

    /// Which of `connected` screens (left to right) run it: see
    /// [`screens_on`].
    pub fn screens_on(&self, connected: usize) -> Vec<bool> {
        screens_on(&self.monitors, connected)
    }

    /// Encode as TOML, with a comment explaining the keys (for editing the
    /// file by hand).
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        let body = toml::to_string_pretty(self)?;
        Ok(format!(
            "# Alien Aquarium settings. Keys:\n\
             #   play       \"best\", \"showcase\" (a quick tour of all, the best first), \"evolution\", \"giants\",\n\
             #              \"finds\", \"all\", or a world's name\n\
             #   interval   minutes each world plays: 1, 2, 3, 5 or 10 (giants twice)\n\
             #   palette    \"animal\", \"random\" or \"rainbow\"\n\
             #   framing    \"rising\", \"falling\", \"thirds\" or \"off\"\n\
             #   look       \"glow\" or \"membranes\"\n\
             #   speed      \"calm\", \"normal\" or \"lively\"\n\
             #   size       creature size: \"large\", \"normal\" or \"fine\"\n\
             #   subtitles  true or false\n\
             #   fps        15, 30 or 60\n\
             #   monitors   [true, false, ...] per screen left to right (missing = on)\n\n{body}"
        ))
    }

    /// Write the settings file, creating its directory (normalised).
    pub fn save(&self) -> Result<(), SettingsError> {
        let path = Self::path().ok_or(SettingsError::NoDirectory)?;
        self.save_to(&path)
    }

    /// Write to a specific file (see [`Settings::save`]).
    pub fn save_to(&self, path: &Path) -> Result<(), SettingsError> {
        let io = |source| SettingsError::Io {
            path: path.to_path_buf(),
            source,
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        std::fs::write(path, self.clone().normalized().to_toml()?).map_err(io)?;
        tracing::info!(path = %path.display(), "settings saved");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_speed_divides_evenly_at_every_rate() {
        for speed in [SpeedChoice::Calm, SpeedChoice::Normal, SpeedChoice::Lively] {
            for fps in FPS_CHOICES {
                let sps = speed.steps_per_second();
                assert_eq!(sps % fps, 0, "{speed:?} at {fps} fps");
                let s = Settings {
                    speed,
                    ..Settings::default()
                };
                assert_eq!(s.steps_per_frame(fps) * fps, sps);
            }
        }
    }

    #[test]
    fn every_default_is_a_decision_and_files_round_trip() {
        // Changing a default is a no-op for anyone with a saved file; this
        // test is here to make that choice deliberate.
        let d = Settings::default();
        assert_eq!(d.version, 1);
        // The owner: the showcase is a quick tour, ordinary runs follow
        // the interval; Evolution by default (2026-12-19, with Reset).
        assert_eq!(d.play, "evolution");
        assert_eq!(d.interval, 3);
        // The owner: animal palettes by default (2026-12-18), then random
        // (2026-12-19), then less random: the calmer shades they chose over
        // the rainbow random (2026-12-20).
        assert_eq!(d.palette, PaletteChoice::LessRandom);
        assert_eq!(d.framing, FramingChoice::Rising);
        // Glow (the owner, 2026-12-19).
        assert_eq!(d.look, LookChoice::Glow);
        // Normal speed at 60 frames (the owner, 2026-12-19, after a day of
        // Calm): 300 steps a second, an even 5 a frame; 2 points a texel.
        assert_eq!(d.speed, SpeedChoice::Normal);
        assert_eq!(d.size, SizeChoice::Normal);
        assert_eq!(d.steps_per_frame(d.fps), 5);
        assert_eq!(d.points_per_texel(), 2.0);
        assert!(d.subtitles);
        // 60 frames (Auto, offered for a day, was taken out again: a file
        // with it reads as 60).
        assert_eq!(d.fps, 60);
        assert_eq!(Settings::parse("fps = 0").unwrap().fps, 60);
        assert!(d.monitors.is_empty());
        let dir =
            std::env::temp_dir().join(format!("alien-aquarium-settings-{}", std::process::id()));
        let path = dir.join("settings.toml");
        let s = Settings {
            play: "Caterpillars".into(),
            interval: 5,
            palette: PaletteChoice::Rainbow,
            framing: FramingChoice::Off,
            look: LookChoice::Membranes,
            speed: SpeedChoice::Lively,
            size: SizeChoice::Fine,
            subtitles: false,
            fps: 60,
            monitors: vec![true, false, true],
            ..Settings::default()
        };
        s.save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path), s);
        assert_eq!(
            Settings::load_from(&dir.join("missing.toml")),
            Settings::default()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lenient_parsing_and_normalisation() {
        assert_eq!(Settings::parse("").unwrap(), Settings::default());
        let s = Settings::parse("fps = 50\ninterval = 4\nextra = 1\nmonitors = [false, false]")
            .unwrap();
        assert_eq!((s.fps, s.interval), (60, 3));
        assert_eq!(s.monitors, vec![true, false]);
        assert_eq!(s.version, VERSION);
        assert!(Settings::parse("palette = \"plaid\"").is_err());
        let less = Settings::parse("palette = \"less-random\"").unwrap();
        assert_eq!(less.palette, PaletteChoice::LessRandom);
        let day = Settings::parse("palette = \"time-of-day\"").unwrap();
        assert_eq!(day.palette, PaletteChoice::TimeOfDay);
        assert_eq!(
            Settings::parse("palette = \"random\"").unwrap().palette,
            PaletteChoice::Random
        );
        assert_eq!(
            Settings::parse("framing = \"falling\"").unwrap().framing,
            FramingChoice::Falling
        );
    }

    #[test]
    fn speed_is_per_second_whatever_the_frame_rate() {
        let s = |speed| Settings {
            speed,
            ..Settings::default()
        };
        assert_eq!(s(SpeedChoice::Normal).steps_per_frame(15), 20);
        assert_eq!(s(SpeedChoice::Normal).steps_per_frame(60), 5);
        assert_eq!(s(SpeedChoice::Calm).steps_per_frame(30), 6);
        assert_eq!(s(SpeedChoice::Calm).steps_per_frame(60), 3);
        assert_eq!(s(SpeedChoice::Lively).steps_per_frame(30), 16);
        assert_eq!(s(SpeedChoice::Lively).steps_per_frame(60), 8);
        let parsed = Settings::parse("speed = \"calm\"\nsize = \"large\"").unwrap();
        assert_eq!(parsed.points_per_texel(), 3.0);
        assert_eq!(parsed.speed, SpeedChoice::Calm);
    }

    #[test]
    fn screens_on_keeps_one() {
        assert_eq!(screens_on(&[false, true, true], 3), vec![false, true, true]);
        assert_eq!(screens_on(&[false, true, true], 1), vec![true]);
        assert_eq!(screens_on(&[false], 3), vec![false, true, true]);
        assert!(screens_on(&[], 0).is_empty());
    }

    #[test]
    fn play_names_collections_and_presets() {
        let presets = crate::preset::shipped();
        assert_eq!(Play::parse("Showcase", &presets), Play::Showcase);
        assert_eq!(Play::parse("best", &presets), Play::Best);
        // The showcase's chapters: zoos that can evolve, at their places.
        let tour = Play::Showcase.order(&presets, 5);
        let chapters = Play::Showcase.chapters(&tour, &presets);
        assert_eq!(chapters, CHAPTERS);
        for at in chapters {
            assert!(lineages(&presets[tour[at]]) >= EVOLUTION_LINEAGES);
        }
        assert!(Play::Best.chapters(&tour, &presets).is_empty());
        // The showcase's playlist: Best worlds each with a live mutant, two
        // zoos evolving alone, then the rest; the same from the same seed.
        let best = Play::Best.pool(&presets);
        let list = Play::Showcase.playlist(&presets, 9);
        assert_eq!(list, Play::Showcase.playlist(&presets, 9));
        assert_eq!(list.chapters, [4, 4 + 1 + 2 * 6]);
        for &c in &list.chapters {
            assert!(lineages(&list.presets[c]) >= EVOLUTION_LINEAGES);
        }
        // The showcase plays every world but the simple ones.
        let shown = presets
            .iter()
            .filter(|p| !crate::preset::is_simple(p))
            .count();
        let paired: Vec<&Preset> = list
            .presets
            .iter()
            .enumerate()
            .filter(|(k, _)| !list.chapters.contains(k))
            .map(|(_, p)| p)
            .take(list.presets.len() - list.chapters.len() - (shown - best.len()))
            .collect();
        let mut kept_pairs = 0;
        for pair in paired.chunks(2) {
            assert_ne!(pair[0].saved.configs[0].rule, pair[1].saved.configs[0].rule);
            if pair[0].name == pair[1].name {
                assert!(pair[1].saved.notes.starts_with("A live mutant"));
                assert_eq!(crate::subtitles::technical(pair[1]), "mutant");
            } else {
                assert_eq!(mutant_of(pair[1]), Some(pair[0].name.as_str()));
                kept_pairs += 1;
            }
        }
        assert!(kept_pairs >= 1);
        // Each kept partner plays once: two worlds fewer than all live.
        assert_eq!(list.presets.len(), shown + best.len() - 2 - 2 * kept_pairs);
        // Watchers' pair is one of its kept mutants, which plays once.
        let kept = ["Frogspawn", "Fantails", "Watchcells", "Leviathan"];
        let at = list
            .presets
            .iter()
            .position(|p| p.name == "Watchers")
            .unwrap();
        let next = &list.presets[at + 1];
        assert!(kept.contains(&next.name.as_str()), "{}", next.name);
        assert_eq!(
            list.presets.iter().filter(|p| p.name == next.name).count(),
            1
        );
        assert_eq!(mutant_of(next), Some("Watchers"));
        assert_eq!(
            mutant_of(crate::preset::find("Tadpoles").as_ref().unwrap()),
            None
        );
        // The showcase is everything but the simple ones, the best first;
        // Simple is exactly those, All everything.
        let best = Play::Best.pool(&presets);
        let tour = Play::Showcase.order(&presets, 3);
        let not_simple: Vec<usize> = (0..presets.len())
            .filter(|&i| !crate::preset::is_simple(&presets[i]))
            .collect();
        assert_eq!(tour.len(), not_simple.len());
        let mut sorted = tour.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, not_simple);
        let simple = Play::parse("simple", &presets);
        assert_eq!(simple, Play::Simple);
        assert_eq!(simple.pool(&presets).len(), 99);
        assert!(simple.pool(&presets).iter().all(|i| !best.contains(i)));
        assert_eq!(Play::All.pool(&presets).len(), presets.len());
        let mut head = tour[..best.len()].to_vec();
        head.sort_unstable();
        let mut best_sorted = best.clone();
        best_sorted.sort_unstable();
        assert_eq!(head, best_sorted);
        assert_eq!(Play::parse("giants", &presets), Play::Giants);
        assert_eq!(
            Play::parse("caterpillars", &presets),
            Play::One("Caterpillars".into())
        );
        assert_eq!(Play::parse("no such world", &presets), Play::Best);
        assert_eq!(
            Play::Giants.pool(&presets).len(),
            crate::showcase::GIANTS.len()
        );
        assert_eq!(
            Play::Finds.pool(&presets).len(),
            presets
                .iter()
                .filter(|p| p.category == "Found" && !crate::preset::is_simple(p))
                .count()
        );
        assert_eq!(Play::All.pool(&presets).len(), presets.len());
        assert_eq!(Play::One("Orchids".into()).pool(&presets).len(), 1);
        assert_eq!(Play::parse(Play::Giants.name(), &presets), Play::Giants);
        assert_eq!(Play::parse("evolution", &presets), Play::Evolution);
        let evolving = Play::Evolution.pool(&presets);
        assert!(evolving.len() >= 10, "{}", evolving.len());
        assert!(
            evolving
                .iter()
                .all(|&i| lineages(&presets[i]) >= EVOLUTION_LINEAGES)
        );
        assert!(
            evolving
                .iter()
                .all(|i| Play::Best.pool(&presets).contains(i))
        );
    }
}
