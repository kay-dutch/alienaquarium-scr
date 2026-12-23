//! The show: what plays, and when, on whatever screens a host gives it.
//! Shared by the app (winit windows) and the macOS saver (one view per
//! screen), so both play the same way.
//!
//! One world covers the desk (every screen the show draws on), stepped
//! once a frame and drawn on every screen: the playlist in slots of the
//! interval (giants twice as long); the first world fading in from black,
//! each next one revealed by a page turn on every screen at once (the old
//! world's last frame lifted off from the bottom left corner, two
//! seconds); a palette per world; the framing; the captions (the title
//! card, each world's name) on the reference screen, the primary monitor's.
//!
//! The show keeps its own clock, advanced by each frame's `dt`: a host
//! paused while nobody sees it resumes where it was, and a headless one
//! runs on frames.

use std::time::Duration;

use fluoddity_core::config::{Boundary, SimulationConfig};
use fluoddity_core::desk::Desk;
use fluoddity_core::display::{Look, View};
use fluoddity_core::evolution::Policy;
use fluoddity_core::framing::Mood;
use fluoddity_core::layout::Layout;
use fluoddity_core::palette::{Kind, Palette};
use fluoddity_core::preset::Preset;
use fluoddity_core::ripples::Rain;
use fluoddity_core::search::Rng;
use fluoddity_core::subtitles::{self, Caption, Timeline};

use crate::display::Ripples;
use crate::evolve::{Birth, Evolver};
use crate::frame::{Screen, frame};
use crate::framing::Framing;
use crate::{Display, Gpu, Simulation};

/// How a show plays.
#[derive(Debug, Clone)]
pub struct ShowOptions {
    /// The playlist, in playing order.
    pub presets: Vec<Preset>,
    /// The first to play.
    pub preset: usize,
    /// Each world's slot (giants twice as long); none: one plays without
    /// end.
    pub interval: Option<Duration>,
    /// The first world's fade in from black.
    pub fade: Duration,
    /// Palettes of this kind from this seed, a fresh one per world; none:
    /// the rainbow.
    pub palette: Option<(Kind, u64)>,
    /// Framing in this mood; none: off.
    pub framing: Option<Mood>,
    /// Other species in every world.
    pub with: Vec<Preset>,
    /// The title card's name and version; none: no captions at all.
    pub title: Option<(String, String)>,
    /// How frames are finished.
    pub look: Look,
    /// Physics sub-steps per frame (at `fps`).
    pub steps: u32,
    /// Where grid-start presets place their cohorts.
    pub layout: Layout,
    /// Frames a second (the framing's clock).
    pub fps: u32,
    /// Points per canvas texel.
    pub texel: f64,
    /// Headless: wait for the framing's counts (reproducible frames).
    pub headless: bool,
    /// A quick tour (the showcase): each world [`TOUR_SECONDS`], drawn
    /// from this seed, instead of the interval.
    pub tour: Option<u64>,
    /// Every world evolves (lineages by cohort), so.
    pub evolve: Option<Evolve>,
    /// The tour's evolution chapters: these places in `presets` evolve
    /// (generations of [`CHAPTER_GENERATION_SECONDS`]) for
    /// [`CHAPTER_SECONDS`] instead of a tour slot, so a demo shows births.
    pub chapters: Vec<usize>,
    /// Cell types (multicellular bodies); one type: upstream's worlds.
    pub cell_types: fluoddity_core::celltypes::CellTypes,
    /// The hue tilt: colours drift this many turns either way across the
    /// desk, so their bands lie along the rising diagonal; 0 off.
    pub hue_tilt: f32,
    /// The hour (local, 0-24) time-of-day palettes follow; none: the
    /// clock's.
    pub hour: Option<f64>,
    /// The colour merge's strength (0 off, up to 1): a creature two
    /// species merged into takes one colour (`Display::merge_colours`).
    pub merge_colours: f32,
    /// How one world gives way to the next.
    pub transition: Transition,
}

/// The show's hue tilt (the owner: colours should gently follow the rising
/// diagonal).
pub const HUE_TILT: f32 = 0.1;

/// The colour merge's strength: a body whose particles' hues spread round
/// the wheel (after merges, metamorphoses) moves this share of the way to
/// their mean, so it shows a colour rather than grey (the owner: full
/// strength "really bright and rainbowy", half "pretty good", then "tone
/// down merging colors even more").
pub const MERGE_COLOURS: f32 = 0.3;

/// How worlds evolve (`fluoddity_core::evolution`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Evolve {
    /// Start from this many lineages, the preset's rule strongly mutated,
    /// instead of the preset's own cohorts.
    pub lineages: Option<usize>,
    /// Seconds per generation.
    pub generation_seconds: f64,
    /// How far the worst lineage must trail the best for a birth
    /// (`Policy::gap`).
    pub gap: f32,
    /// Scoring rounds without a birth before one is forced
    /// (`Policy::patience`; 0 never).
    pub patience: u32,
    /// Children's mutations are drawn from this.
    pub seed: u64,
}

/// A metamorphosis under way: each slot's baked rule, before and after.
#[derive(Debug)]
struct Morph {
    from: Vec<SimulationConfig>,
    to: Vec<SimulationConfig>,
    /// When it begins, on the show's clock, and how long it takes.
    start: f64,
    seconds: f64,
    /// The blend last written to the slots, 0 to 1.
    written: f32,
}

/// The least change of blend written to the slots (50 steps a change).
const MORPH_STEP: f32 = 0.02;

/// How long a birth's caption shows (fades included).
const BIRTH_CAPTION_SECONDS: f64 = 3.0;

/// Seconds per generation in the show.
pub const GENERATION_SECONDS: f64 = 20.0;

/// How long an evolution chapter of the tour plays, in seconds.
pub const CHAPTER_SECONDS: f64 = 60.0;

/// Seconds per generation in a chapter: quick, so a minute holds a birth
/// or two.
pub const CHAPTER_GENERATION_SECONDS: f64 = 12.0;

/// A chapter's birth threshold: low, since its zoo's lineages may all
/// score low (Veinwork's best was 0.12-0.22: at the show's 0.25 nothing
/// was ever born there).
pub const CHAPTER_GAP: f32 = 0.08;

/// How long each world plays in the tour, at least and at most (the
/// owner: 5-7 seconds, then "10 or 12 seconds").
pub const TOUR_SECONDS: (f64, f64) = (10.0, 12.0);

impl ShowOptions {
    /// How `settings` play: the playlist from `presets` (a collection
    /// shuffled from `seed`, or one preset without end), the interval, the
    /// palettes (from `seed`), the framing, the captions (the title card
    /// naming `title`, the name and version), the frame rate, the speed
    /// (sub-steps a frame for the frame rate) and the size (points a
    /// texel); the rest as the app's defaults (no motion blur, bloom, the
    /// honeycomb, a 2 s fade in).
    pub fn from_settings(
        settings: &fluoddity_core::settings::Settings,
        presets: &[Preset],
        seed: u64,
        title: (String, String),
    ) -> ShowOptions {
        use fluoddity_core::settings::Play;
        let play = Play::parse(&settings.play, presets);
        let playlist = play.playlist(presets, seed);
        let interval = match play {
            Play::One(_) => None,
            _ => Some(Duration::from_secs(u64::from(settings.interval) * 60)),
        };
        let tour = (play == Play::Showcase).then_some(seed);
        let evolve = (play == Play::Evolution).then_some(Evolve {
            lineages: None,
            generation_seconds: GENERATION_SECONDS,
            gap: Policy::default().gap,
            patience: Policy::default().patience,
            seed,
        });
        let fps = settings.fps;
        ShowOptions {
            presets: playlist.presets,
            preset: 0,
            interval,
            fade: Duration::from_secs(2),
            palette: settings.palette_kind().map(|kind| (kind, seed)),
            framing: settings.mood(),
            with: Vec::new(),
            title: settings.subtitles.then_some(title),
            look: Look {
                membranes: settings.look == fluoddity_core::settings::LookChoice::Membranes,
                ..Look::default()
            },
            steps: settings.steps_per_frame(fps),
            layout: Layout::default(),
            fps,
            texel: settings.points_per_texel(),
            headless: false,
            tour,
            evolve,
            chapters: playlist.chapters,
            cell_types: fluoddity_core::celltypes::CellTypes::default(),
            hue_tilt: HUE_TILT,
            hour: None,
            merge_colours: MERGE_COLOURS,
            transition: Transition::default(),
        }
    }
}

/// The hour time-of-day palettes follow: `fixed`, or the local clock's.
fn hour_now(fixed: Option<f64>) -> f64 {
    fixed.unwrap_or_else(crate::clock::local_hour)
}

/// A world's caption: its name, and in brackets its technical name, or
/// "evolving" when it evolves.
fn world_caption(evolving: bool, preset: &Preset, with: &[&Preset]) -> Caption {
    let caption = subtitles::of_world(preset, with);
    match (evolving, caption.runs.first()) {
        (true, Some(name)) => Caption::world(&name.text, "evolving"),
        _ => caption,
    }
}

/// How one world gives way to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Transition {
    /// Drops fall on the old world and their rings wash it away (ours;
    /// `fluoddity_core::ripples`).
    #[default]
    Rings,
    /// The old world fades to black and its page turns.
    Page,
}

/// Before rings, the old world fades (still running) to this share of its
/// brightness, and stops only then, nearly dark, under the drops (the owner:
/// "The old world is very noticeably stopping before disappearing", then
/// "The fade is too slow. We can do it faster and to the greater degree";
/// total black was tried and read less like water: "I think the previous
/// was better"): a glimmer the rings still visibly wash away.
pub const RINGS_CLOSE_TO: f32 = 0.03;

/// How long that fade takes, in seconds.
pub const RINGS_CLOSE_SECONDS: f64 = 0.3;

/// The rings' refraction: the pictures move up to this many wavelengths
/// where the water is steepest (above ~0.15 the picture folds over itself
/// between crests: staircase artefacts).
pub const RING_REFRACTION: f64 = 0.12;

/// The rings' highlights.
pub const RING_HIGHLIGHT: f32 = 1.0;

/// How long a page turn takes, in seconds (the owner: 2, then "shorter,
/// maybe 1 sec").
pub const TURN_SECONDS: f64 = 1.0;

/// How long the old world fades, still running, before its page turns or
/// the drops fall (a still of a world was a visible stop: the owner,
/// "quickly fade it to black before stopping, and then immediately turn the
/// page"; before rings it fades to [`RINGS_CLOSE_TO`]).
pub const CLOSE_SECONDS: f64 = 0.5;

/// The first world stays black this long before it fades in: the first
/// frames stutter while the GPU compiles and warms up (the owner: "fade
/// from black at startup to hide the stutter").
pub const STARTUP_HOLD_SECONDS: f64 = 0.75;

/// One screen of a frame: its display, where it presents, and its index
/// on the desk.
#[derive(Debug)]
pub struct Output<'a> {
    /// The display.
    pub display: &'a mut Display,
    /// Where it presents.
    pub target: &'a wgpu::TextureView,
    /// Its screen on the desk.
    pub index: usize,
}

/// The show.
#[derive(Debug)]
pub struct Show {
    options: ShowOptions,
    preset: usize,
    /// The show's clock, in seconds.
    time: f64,
    /// When the world playing started, on the clock.
    slot_start: f64,
    /// Still the first world (it fades in; later ones turn in).
    first_world: bool,
    /// A change of world asked for (keys), made at the next frame.
    queued: Option<isize>,
    /// The world fading out, when it began, and the world to play next.
    closing: Option<(f64, isize)>,
    /// When the page turn (or the rings) began, on the clock.
    turn_start: Option<f64>,
    /// The rings' drops, while they fall.
    rain: Option<Rain>,
    /// The look of the last frame (the page is kept as it was shown).
    last_look: Look,
    /// Worlds played so far (the tour's slots are drawn by it).
    worlds: u64,
    /// The world's evolution, once its rules are baked; `evolve_due`: start
    /// it after the next frame.
    evolver: Option<Evolver>,
    evolve_due: bool,
    /// The world's metamorphosis, once its rules are baked (`morph_due`:
    /// read them after the next frame).
    morph: Option<Morph>,
    morph_due: bool,
    palette: Option<Palette>,
    palettes: u64,
    captions: Timeline,
    desk: Option<Desk>,
    simulation: Option<Simulation>,
    framing: Option<Framing>,
    frames: u64,
}

impl Show {
    /// A show; nothing plays until [`Show::build`] gives it a desk.
    pub fn new(options: ShowOptions) -> Show {
        let preset = options.preset.min(options.presets.len().saturating_sub(1));
        if let Some(first) = options.presets.get(preset) {
            tracing::info!(category = %first.category, name = %first.name, at = "0.00", "preset");
        }
        let mut captions = Timeline::default();
        if let Some((name, version)) = &options.title {
            captions.show(Caption::title(name, version), 0.0, subtitles::TITLE_SECONDS);
            let with: Vec<&Preset> = options.with.iter().collect();
            captions.show(
                world_caption(
                    options.evolve.is_some() || options.chapters.contains(&preset),
                    &options.presets[preset],
                    &with,
                ),
                0.0,
                subtitles::WORLD_SECONDS,
            );
        }
        let palette = options
            .palette
            .map(|(kind, seed)| Palette::draw(kind, seed, hour_now(options.hour)));
        Show {
            last_look: options.look,
            options,
            preset,
            time: 0.0,
            slot_start: 0.0,
            first_world: true,
            worlds: 0,
            evolver: None,
            evolve_due: false,
            morph: None,
            morph_due: false,
            queued: None,
            closing: None,
            turn_start: None,
            rain: None,
            palette,
            palettes: 1,
            captions,
            desk: None,
            simulation: None,
            framing: None,
            frames: 0,
        }
    }

    /// The preset playing.
    pub fn current(&self) -> &Preset {
        &self.options.presets[self.preset]
    }

    /// The desk the world covers, once built.
    pub fn desk(&self) -> Option<&Desk> {
        self.desk.as_ref()
    }

    /// The world, once built.
    pub fn simulation_mut(&mut self) -> Option<&mut Simulation> {
        self.simulation.as_mut()
    }

    /// How frames are finished (keys change it).
    pub fn look_mut(&mut self) -> &mut Look {
        &mut self.options.look
    }

    /// Frames drawn.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The cell types of `preset`'s world: its own, else the show's.
    fn cell_types_of(&self, preset: &Preset) -> fluoddity_core::celltypes::CellTypes {
        preset.saved.cell_types.unwrap_or(self.options.cell_types)
    }

    /// The species of `preset`'s world: it, and the `with` ones.
    fn species(&self, preset: &Preset) -> Vec<(SimulationConfig, usize)> {
        let with: Vec<&Preset> = self.options.with.iter().collect();
        fluoddity_core::ecosystem::species(preset, &with)
    }

    /// A world over `desk`, from the current preset's start (and its slot
    /// starting again); screen `reference` is the main one (large bodies
    /// are centred there).
    pub fn build(&mut self, gpu: &Gpu, desk: Desk, reference: usize) {
        let preset = self.current().clone();
        let paced =
            fluoddity_core::showcase::steps_for(&preset, self.options.steps, self.options.fps);
        if paced < self.options.steps {
            tracing::info!(
                steps = paced,
                of = self.options.steps,
                "paced: it flashes at full speed"
            );
        }
        let mut simulation = Simulation::new(
            &gpu.device,
            &gpu.queue,
            &preset.saved.configs[0],
            preset.saved.world,
            desk.canvas,
            desk.entities,
        );
        simulation.set_layout(self.options.layout);
        let types = self.cell_types_of(&preset);
        if types.count() > 1 {
            simulation.set_cell_types(types);
        }
        if !self.options.with.is_empty() || preset.saved.configs.len() > 1 {
            simulation.set_species(&self.species(&preset), preset.saved.world);
        }
        tracing::info!(
            screens = ?desk.screens,
            bounds = ?desk.bounds,
            canvas = ?desk.canvas,
            entities = desk.entities,
            preset = preset.name,
            "world"
        );
        self.framing = self.options.framing.map(|mood| {
            let mut f = Framing::new(&gpu.device, &gpu.queue, &simulation, &desk, mood, reference);
            f.reset(preset.saved.world.boundary == Boundary::Wrap);
            f
        });
        self.desk = Some(desk);
        self.simulation = Some(simulation);
        self.slot_start = self.time;
        self.turn_start = None;
        self.begin_evolution();
        self.morph = None;
        self.morph_due = self.current().saved.metamorph.is_some();
    }

    /// A new world evolves, when the show evolves: from `lineages` strong
    /// mutants of the lead's rule, if asked; the evolver itself starts
    /// after the world's first frame (it reads the baked rules).
    fn begin_evolution(&mut self) {
        self.evolver = None;
        let Some(evolve) = self.evolution() else {
            return;
        };

        if let (Some(n), Some(simulation)) = (evolve.lineages, &mut self.simulation) {
            let lead = self.options.presets[self.preset].clone();
            let mut rng = Rng::new(evolve.seed ^ self.worlds);
            let species =
                fluoddity_core::evolution::primordial(&lead.saved.configs[0], n, &mut rng);
            simulation.set_species(&species, lead.saved.world);
        }
        self.evolve_due = true;
    }

    /// Metamorphosis's part of a frame: after the world's first frame, read
    /// its baked rules and bake the ones it becomes; then, a little at a
    /// time, blend each slot's rule from the first to the second.
    fn metamorphose(&mut self) {
        let Some(simulation) = &mut self.simulation else {
            return;
        };
        let preset = &self.options.presets[self.preset];
        if self.morph_due {
            self.morph_due = false;
            let Some(m) = preset.saved.metamorph.clone() else {
                return;
            };
            let mut species = fluoddity_core::ecosystem::species(
                preset,
                &self.options.with.iter().collect::<Vec<_>>(),
            );
            let from = simulation.read_configs();
            species[0].0.rule = m.rule.clone();
            let to = simulation.bake_rules(&species);
            match (from, to) {
                (Ok(from), Ok(to)) if from.len() == to.len() => {
                    tracing::info!(
                        slots = from.len(),
                        start = m.start,
                        seconds = m.seconds,
                        "metamorphosis"
                    );
                    self.morph = Some(Morph {
                        from,
                        to,
                        start: self.slot_start + m.start,
                        seconds: m.seconds,
                        written: 0.0,
                    });
                }
                (Err(e), _) | (_, Err(e)) => tracing::warn!(error = %e, "metamorphosis"),
                _ => tracing::warn!("metamorphosis: the worlds' slots differ"),
            }
            return;
        }
        let Some(morph) = &mut self.morph else { return };
        let t = ((self.time - morph.start) / morph.seconds).clamp(0.0, 1.0);
        // Smooth in and out; written when it has moved enough to matter.
        let s = (t * t * (3.0 - 2.0 * t)) as f32;
        if (s - morph.written).abs() < MORPH_STEP && !(s == 1.0 && morph.written < 1.0) {
            return;
        }
        morph.written = s;
        for (i, (a, b)) in morph.from.iter().zip(&morph.to).enumerate() {
            let mut slot = a.clone();
            slot.rule = a
                .rule
                .iter()
                .zip(&b.rule)
                .map(|(x, y)| x + (y - x) * f64::from(s))
                .collect();
            simulation.set_slot(i, &slot);
        }
    }

    /// Whether the world playing is one of the tour's evolution chapters.
    fn chapter(&self) -> bool {
        self.options.chapters.contains(&self.preset)
    }

    /// How the world playing evolves, if it does: every world when the
    /// show evolves, else a chapter of the tour, quickly.
    fn evolution(&self) -> Option<Evolve> {
        self.options.evolve.or_else(|| {
            self.chapter().then(|| Evolve {
                lineages: None,
                generation_seconds: CHAPTER_GENERATION_SECONDS,
                gap: CHAPTER_GAP,
                patience: Policy::default().patience,
                seed: self.options.tour.unwrap_or(0),
            })
        })
    }

    /// Forget the world (its device is gone): the next frame waits for
    /// [`Show::build`].
    pub fn drop_world(&mut self) {
        self.simulation = None;
        self.framing = None;
        self.desk = None;
        self.evolver = None;
    }

    /// Play preset `index` (wrapping) from its start, now.
    fn set_preset(&mut self, index: isize) {
        let n = self.options.presets.len() as isize;
        self.preset = index.rem_euclid(n) as usize;
        self.slot_start = self.time;
        let preset = self.current().clone();
        tracing::info!(
            category = %preset.category,
            name = %preset.name,
            at = format_args!("{:.2}", self.time),
            "preset"
        );
        let species = self.species(&preset);
        let types = self.cell_types_of(&preset);
        if let Some(simulation) = &mut self.simulation {
            if simulation.cell_types() != types {
                simulation.set_cell_types(types);
            }
            simulation.set_species(&species, preset.saved.world);
        }
        if let Some(framing) = &mut self.framing {
            framing.reset(preset.saved.world.boundary == Boundary::Wrap);
        }
        self.worlds += 1;
        self.begin_evolution();
        self.morph = None;
        self.morph_due = self.current().saved.metamorph.is_some();
        if self.options.title.is_some() {
            // Over the old world's name; in the tour, gone before the
            // next world comes.
            let with: Vec<&Preset> = self.options.with.iter().collect();
            let lasts = self.slot_seconds().map_or(subtitles::WORLD_SECONDS, |s| {
                subtitles::WORLD_SECONDS.min(s - 0.5)
            });
            self.captions.cut_in(
                world_caption(self.evolution().is_some(), &preset, &with),
                self.time,
                lasts,
            );
        }
        self.next_palette();
    }

    /// How long the world playing plays, in seconds: its tour slot (drawn
    /// from the tour's seed and the world's number), else the interval
    /// (giants twice); none: without end.
    fn slot_seconds(&self) -> Option<f64> {
        if self.chapter() {
            return Some(CHAPTER_SECONDS);
        }
        if let Some(seed) = self.options.tour {
            let mut rng = fluoddity_core::search::Rng::new(seed ^ self.worlds.wrapping_mul(0x9e37));
            let (least, most) = TOUR_SECONDS;
            return Some(least + (most - least) * rng.unit());
        }
        self.options
            .interval
            .map(|base| fluoddity_core::showcase::slot(self.current(), base).as_secs_f64())
    }

    /// The next preset, from the next frame (with a page turn).
    pub fn next(&mut self) {
        self.queued = Some(self.preset as isize + 1);
    }

    /// The colour merge's strength ([`ShowOptions::merge_colours`]; 0 off).
    pub fn merge_colours(&self) -> f32 {
        self.options.merge_colours
    }

    /// Set the colour merge's strength, from the next frame.
    pub fn set_merge_colours(&mut self, strength: f32) {
        self.options.merge_colours = strength.clamp(0.0, 1.0);
        tracing::info!(strength = self.options.merge_colours, "colour merge");
    }

    /// The previous preset, from the next frame (with a page turn).
    pub fn previous(&mut self) {
        self.queued = Some(self.preset as isize - 1);
    }

    /// A change of world asked for or under way (the page not yet turned).
    pub fn changing(&self) -> bool {
        self.queued.is_some() || self.closing.is_some()
    }

    /// The preset playing is the list's last.
    pub fn is_last(&self) -> bool {
        self.preset + 1 >= self.options.presets.len()
    }

    /// The world from its start again.
    pub fn restart(&mut self) {
        if let Some(simulation) = &mut self.simulation {
            simulation.reset();
            tracing::info!("restart");
        }
    }

    /// Draw the next palette, when palettes are on.
    pub fn next_palette(&mut self) {
        let Some((kind, seed)) = self.options.palette else {
            return;
        };
        let hour = hour_now(self.options.hour);
        let palette = Palette::draw(kind, seed.wrapping_add(self.palettes), hour);
        self.palettes += 1;
        tracing::info!(name = palette.name, stops = palette.stops.len(), "palette");
        self.palette = Some(palette);
    }

    /// Palettes of `kind` from now on (a fresh seed when they were off),
    /// starting with the next.
    pub fn use_palettes(&mut self, kind: Kind, seed: u64) {
        let seed = self.options.palette.map_or(seed, |(_, s)| s);
        self.options.palette = Some((kind, seed));
        self.next_palette();
    }

    /// The kind of palette in use, if any.
    pub fn palette_kind(&self) -> Option<Kind> {
        self.options.palette.map(|(kind, _)| kind)
    }

    /// Upstream's rainbow from now on.
    pub fn rainbow(&mut self) {
        self.options.palette = None;
        self.palette = None;
        tracing::info!("rainbow");
    }

    /// Whether the first world is still fading in from black (a change
    /// then needs no fade out: there is next to nothing to fade).
    fn first_world_fading(&self) -> bool {
        self.first_world
            && self.time - self.slot_start < STARTUP_HOLD_SECONDS + self.options.fade.as_secs_f64()
    }

    /// The view of screen `index` (of `size` pixels) on the desk now.
    fn view(&self, index: usize, size: [u32; 2]) -> Option<View> {
        let desk = self.desk.as_ref()?;
        let shift = self.framing.as_ref().map_or([0.0; 2], Framing::shift);
        Some(View {
            shift,
            ..desk.view(index.min(desk.screens.len().saturating_sub(1)), size)
        })
    }

    /// How long the old world fades before the transition.
    fn close_seconds(&self) -> f64 {
        match self.options.transition {
            Transition::Rings => RINGS_CLOSE_SECONDS,
            Transition::Page => CLOSE_SECONDS,
        }
    }

    /// The rings `elapsed` seconds in, on screen `index` of the desk, a
    /// target of `size` pixels; none without rain.
    fn ripples(&self, index: usize, size: [u32; 2], elapsed: f64) -> Option<Ripples> {
        let rain = self.rain.as_ref()?;
        let screen = *self.desk.as_ref()?.screens.get(index)?;
        let scale = f64::from(size[0]) / screen.w.max(1.0);
        let px = |v: f64| (v * scale) as f32;
        Some(Ripples {
            drops: rain
                .drops
                .iter()
                .map(|d| {
                    [
                        px(d.centre[0] - screen.x),
                        px(d.centre[1] - screen.y),
                        px(rain.radius(d, elapsed)),
                        d.strength as f32,
                    ]
                })
                .collect(),
            wavelength: px(rain.wavelength),
            train: px(rain.train()),
            refraction: px(RING_REFRACTION * rain.wavelength),
            highlight: RING_HIGHLIGHT,
            calm: Rain::calm(elapsed) as f32,
            fading: Rain::fading(elapsed) as f32,
            step: px(rain.speed / f64::from(self.options.fps.max(1))),
        })
    }

    /// One frame on `outputs`, `dt` seconds after the last (the reference
    /// screen's index on the desk: the captions show there): the next
    /// world when this one's slot is over or a key asked (each screen's
    /// last frame kept, to turn away), the first world's fade, the page
    /// turn, the captions, the framing, one step of the world, and every
    /// screen drawn. Submitted; the host presents.
    pub fn frame(
        &mut self,
        gpu: &Gpu,
        outputs: &mut [Output<'_>],
        reference: usize,
        dt: f64,
    ) -> Option<Birth> {
        self.time += dt.max(0.0);
        let many = self.options.presets.len() > 1;
        let due = many
            && self
                .slot_seconds()
                .is_some_and(|slot| self.time - self.slot_start >= slot);
        // A change asked for or due: the old world fades to black first
        // (still running), then its page turns.
        let asked = self
            .queued
            .take()
            .or_else(|| (due && self.closing.is_none()).then_some(self.preset as isize + 1));
        if let Some(index) = asked {
            if self.simulation.is_some() && !self.first_world_fading() {
                let start = self.closing.map_or(self.time, |(start, _)| start);
                self.closing = Some((start, index));
            } else {
                self.closing = Some((self.time - self.close_seconds(), index));
            }
        }
        let change = self
            .closing
            .filter(|&(start, _)| self.time - start >= self.close_seconds())
            .map(|(_, index)| index);
        if let Some(index) = change {
            self.closing = None;
            if self.simulation.is_some() {
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                for o in outputs.iter_mut() {
                    if let Some(view) = self.view(o.index, o.display.size()) {
                        o.display.keep_page(&mut encoder, &view, &self.last_look);
                    }
                }
                gpu.queue.submit([encoder.finish()]);
                self.turn_start = Some(self.time);
                self.rain = match (self.options.transition, &self.desk) {
                    (Transition::Rings, Some(desk)) => Some(Rain::new(
                        desk,
                        &mut Rng::new(0x7269_6e67 ^ self.worlds.wrapping_mul(0x9e37_79b9)),
                    )),
                    _ => None,
                };
            }
            self.set_preset(index);
            self.first_world = false;
        }
        let mut look = self.options.look;
        if self.first_world {
            let since = (self.time - self.slot_start - STARTUP_HOLD_SECONDS).max(0.0);
            look.brightness *= fluoddity_core::showcase::fade(
                Duration::from_secs_f64(since),
                None,
                self.options.fade,
            );
        }
        if let Some((start, _)) = self.closing {
            let t = ((self.time - start) / self.close_seconds()).clamp(0.0, 1.0) as f32;
            // Before rings only down to a glimmer: the rings wash the rest.
            let floor = match self.options.transition {
                Transition::Rings => RINGS_CLOSE_TO,
                Transition::Page => 0.0,
            };
            look.brightness *= 1.0 - (1.0 - floor) * t * t * (3.0 - 2.0 * t);
        }
        self.last_look = look;
        let seconds = if self.rain.is_some() {
            fluoddity_core::ripples::SECONDS
        } else {
            TURN_SECONDS
        };
        let elapsed = self
            .turn_start
            .map(|start| self.time - start)
            .filter(|e| *e < seconds);
        if elapsed.is_none() {
            self.turn_start = None;
            self.rain = None;
        }
        let turn = elapsed
            .filter(|_| self.rain.is_none())
            .map(|e| (e / TURN_SECONDS) as f32);
        let caption = self.captions.at(self.time);
        if let Some(framing) = &mut self.framing {
            let dt = if self.options.headless {
                1.0 / f64::from(self.options.fps.max(1))
            } else {
                dt
            };
            if let Err(e) = framing.step(&gpu.device, &gpu.queue, dt, self.options.headless) {
                tracing::warn!(error = %e, "framing");
            }
        }
        let views: Vec<Option<View>> = outputs
            .iter()
            .map(|o| self.view(o.index, o.display.size()))
            .collect();
        let mut waters: Vec<Option<Ripples>> = outputs
            .iter()
            .map(|o| elapsed.and_then(|e| self.ripples(o.index, o.display.size(), e)))
            .collect();
        // Flashing worlds run no faster than their pace (`showcase::PACED`).
        let steps = fluoddity_core::showcase::steps_for(
            self.current(),
            self.options.steps,
            self.options.fps,
        );
        let Some(simulation) = &mut self.simulation else {
            return None;
        };
        let mut screens: Vec<Screen<'_>> = outputs
            .iter_mut()
            .zip(views)
            .zip(waters.iter_mut())
            .filter_map(|((o, view), water)| {
                o.display.palette.clone_from(&self.palette);
                o.display.hue_tilt = self.options.hue_tilt;
                o.display.merge_colours = self.options.merge_colours;
                o.display.page_turn = turn;
                o.display.ripples = water.take();
                let mine = o.index == reference;
                o.display.set_caption(caption.filter(|_| mine).map(|c| c.0));
                o.display.subtitle_opacity = caption.filter(|_| mine).map_or(0.0, |c| c.1);
                Some(Screen {
                    view: view?,
                    display: o.display,
                    target: o.target,
                })
            })
            .collect();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        frame(&mut encoder, simulation, &mut screens, &look, steps);
        drop(screens);
        gpu.queue.submit([encoder.finish()]);
        self.frames += 1;
        if self.frames.is_multiple_of(600) {
            tracing::debug!(
                frames = self.frames,
                seconds = format_args!("{:.1}", self.time),
                "running"
            );
        }
        self.metamorphose();
        let birth = self.evolve(gpu);
        if let Some(b) = birth {
            // When, into the world (the evolution list is chosen by how
            // soon and how often its worlds give birth).
            tracing::info!(
                generation = b.generation,
                at = format_args!("{:.1}", self.time - self.slot_start),
                "born"
            );
        }
        if let Some(b) = birth
            && self.options.title.is_some()
            && let Some(words) = self.evolver.as_ref().map(|e| e.words(&b))
        {
            // Over the world's name, if it still shows.
            self.captions.cut_in(
                Caption::world(&words, &format!("generation {}", b.generation)),
                self.time,
                BIRTH_CAPTION_SECONDS,
            );
        }
        birth
    }

    /// Evolution's part of a frame: start the evolver once the world's
    /// rules are baked (after its first frame), then let it judge.
    fn evolve(&mut self, gpu: &Gpu) -> Option<Birth> {
        let (Some(evolve), Some(simulation), Some(desk)) =
            (self.evolution(), &mut self.simulation, &self.desk)
        else {
            return None;
        };
        if self.evolve_due {
            self.evolve_due = false;
            match Evolver::new(
                simulation,
                desk,
                Policy {
                    gap: evolve.gap,
                    patience: evolve.patience,
                    ..Policy::default()
                },
                evolve.generation_seconds,
                self.options.fps,
                evolve.seed ^ self.worlds,
            ) {
                Ok(evolver) => {
                    tracing::info!(slots = simulation.slots().len(), "evolving");
                    self.evolver = Some(evolver);
                }
                Err(e) => tracing::warn!(error = %e, "evolution"),
            }
            return None;
        }
        let evolver = self.evolver.as_mut()?;
        match evolver.frame(gpu, simulation, self.options.headless) {
            Ok(birth) => birth,
            Err(e) => {
                tracing::warn!(error = %e, "evolution");
                self.evolver = None;
                None
            }
        }
    }
}
