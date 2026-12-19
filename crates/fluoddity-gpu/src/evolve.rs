//! Evolution's driver: once a generation, sample the particles twice half
//! a second apart, score every slot (`fluoddity_core::evolution`), and if
//! a lineage must die, breed it from the best's baked rule and respawn
//! its particles beside the parent's body.

use anyhow::Result;
use fluoddity_core::config::Boundary;
use fluoddity_core::desk::Desk;
use fluoddity_core::evolution::{self, Grid, Policy, Verdict};
use fluoddity_core::search::Rng;

use crate::{Gpu, Simulation};

/// Density grid cells per side, in canvas texels (as the survey's).
const CELL: u32 = 4;
/// Seconds between the two samples a generation is scored on.
const TRACK_SECONDS: f64 = 0.5;
/// Scoring rounds a newborn is spared: it is still forming (scored one
/// round after birth, children died again at once and the same slots
/// churned).
const GRACE: u64 = 2;

/// A birth: what happened at one generation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Birth {
    /// Generations so far, this one included.
    pub generation: u64,
    /// The slot that died.
    pub dead: usize,
    /// Its parent.
    pub parent: usize,
    /// The parent's founder (the slot its lineage began as).
    pub founder: usize,
    /// The dead slot's score, and the parent's.
    pub scores: (f32, f32),
}

/// Evolution over one world.
#[derive(Debug)]
pub struct Evolver {
    policy: Policy,
    grid: Grid,
    /// Frames per generation, and frames between the two samples.
    period: u32,
    track: u32,
    /// Frames into the generation.
    frame: u32,
    /// The first sample, waiting for the second.
    first: Option<Vec<[f32; 2]>>,
    /// Each slot's founder.
    founders: Vec<usize>,
    /// The scoring round each slot was last born at (none: an original).
    born: Vec<Option<u64>>,
    /// Scoring rounds so far, and births so far.
    rounds: u64,
    generation: u64,
    rng: Rng,
    /// The last generation's verdicts, for the host to show.
    pub verdicts: Vec<Verdict>,
}

impl Evolver {
    /// Evolution of `simulation`'s world over `desk`, a generation every
    /// `generation_seconds` at `fps`, seeded by `seed`.
    pub fn new(
        simulation: &Simulation,
        desk: &Desk,
        policy: Policy,
        generation_seconds: f64,
        fps: u32,
        seed: u64,
    ) -> Evolver {
        let fps = f64::from(fps.max(1));
        let slots = simulation.slots().len();
        Evolver {
            policy,
            grid: Grid {
                cells: [
                    (desk.canvas[0] / CELL).max(1) as usize,
                    (desk.canvas[1] / CELL).max(1) as usize,
                ],
                half: fluoddity_core::sizing::world_half_extent(desk.canvas).map(|e| e as f32),
                wrap: simulation.world().boundary == Boundary::Wrap,
            },
            period: (generation_seconds * fps).round().max(2.0) as u32,
            track: (TRACK_SECONDS * fps).round().max(1.0) as u32,
            frame: 0,
            first: None,
            founders: (0..slots).collect(),
            born: vec![None; slots],
            rounds: 0,
            generation: 0,
            rng: Rng::new(seed),
            verdicts: Vec::new(),
        }
    }

    /// Each slot's founder.
    pub fn founders(&self) -> &[usize] {
        &self.founders
    }

    /// One displayed frame has passed: take a sample when it is time, and
    /// at the generation's end score, select and, if a lineage dies,
    /// breed and respawn it (before the next frame). Returns the birth.
    pub fn frame(&mut self, gpu: &Gpu, simulation: &mut Simulation) -> Result<Option<Birth>> {
        self.frame += 1;
        if self.frame + self.track == self.period {
            self.first = Some(simulation.read_positions()?);
            return Ok(None);
        }
        if self.frame < self.period {
            return Ok(None);
        }
        self.frame = 0;
        let Some(first) = self.first.take() else {
            return Ok(None);
        };
        let second = simulation.read_positions()?;
        let dt = TRACK_SECONDS as f32;
        let n = simulation.slots().len();
        self.verdicts = (0..n)
            .map(|i| {
                let r = simulation.slot_range(i);
                let (s, e) = (r.start as usize, r.end as usize);
                evolution::score(&first[s..e], &second[s..e], dt, &self.grid)
            })
            .collect();
        if self.founders.len() != n {
            self.founders = (0..n).collect();
            self.born = vec![None; n];
        }
        self.rounds += 1;
        let protected: Vec<bool> = self
            .born
            .iter()
            .map(|b| b.is_some_and(|b| self.rounds < b + GRACE))
            .collect();
        let Some(replacement) =
            evolution::select(&self.verdicts, &self.founders, &protected, &self.policy)
        else {
            tracing::debug!(
                best = format_args!(
                    "{:.2}",
                    self.verdicts.iter().map(|v| v.score).fold(0.0, f32::max)
                ),
                worst = format_args!(
                    "{:.2}",
                    self.verdicts.iter().map(|v| v.score).fold(1.0, f32::min)
                ),
                "generation: the world lives"
            );
            return Ok(None);
        };
        let baked = simulation.read_configs()?;
        let Some(parent) = baked.get(replacement.parent) else {
            return Ok(None);
        };
        let child = evolution::child(parent, &self.policy, &mut self.rng);
        simulation.set_slot(replacement.dead, &child);
        let verdict = self.verdicts[replacement.parent];
        let centre = verdict.centre.unwrap_or([0.0, 0.0]);
        let radius = verdict.radius.max(0.03) * 1.5;
        let seed = self.rng.next_u64() as u32;
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        simulation.respawn(&mut encoder, replacement.dead, centre, radius, seed);
        gpu.queue.submit([encoder.finish()]);
        self.founders[replacement.dead] = self.founders[replacement.parent];
        self.born[replacement.dead] = Some(self.rounds);
        self.generation += 1;
        let birth = Birth {
            generation: self.generation,
            dead: replacement.dead,
            parent: replacement.parent,
            founder: self.founders[replacement.parent],
            scores: (self.verdicts[replacement.dead].score, verdict.score),
        };
        tracing::info!(
            generation = birth.generation,
            dead = birth.dead,
            parent = birth.parent,
            founder = birth.founder,
            dead_score = format_args!("{:.2}", birth.scores.0),
            parent_score = format_args!("{:.2}", birth.scores.1),
            "birth"
        );
        Ok(Some(birth))
    }
}
