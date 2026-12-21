//! Evolution's driver: once a generation, sample the particles twice half
//! a second apart, score every slot (`fluoddity_core::evolution`), and if
//! a lineage must die, breed it from the best's baked rule and respawn
//! its particles beside the parent's body.
//!
//! Nothing here stalls a frame unless asked to: the samples are copied to
//! a mappable buffer and read when the GPU has them, scored on a thread of
//! their own (about 30 ms for 200k particles: two frames dropped every
//! generation when it ran on the frame's thread), and the verdicts acted
//! on when they come back (headless runs wait at each step, for
//! reproducible results); the slots' baked rules are read once, when the
//! evolver starts, then kept on the host as children are written.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, mpsc};

use anyhow::Result;
use fluoddity_core::config::{Boundary, SimulationConfig};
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
/// Seconds a birth takes: the dying lineage's particles are reborn beside
/// the parent a slice a frame, so its body dissolves while the bud grows
/// (all at once, the old creature vanished in one frame).
const BIRTH_SECONDS: f64 = 2.0;

/// A mapping's state, set by its callback.
const PENDING: u8 = 0;
const MAPPED: u8 = 1;
const FAILED: u8 = 2;

/// A birth: what happened at one generation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Birth {
    /// Births so far, this one included.
    pub generation: u64,
    /// The slot that died.
    pub dead: usize,
    /// Its parent.
    pub parent: usize,
    /// The parent's founder (the slot its lineage began as).
    pub founder: usize,
    /// The dead slot's score, and the parent's.
    pub scores: (f32, f32),
    /// Generations from the founder: 1 a child, 2 a grandchild...
    pub depth: u32,
    /// The founder's children so far, this one included (depth 1 only).
    pub nth: u32,
}

/// The particles' positions, read back without stalling: a copy of the
/// entity buffer mapped in the background.
#[derive(Debug)]
struct Sample {
    staging: wgpu::Buffer,
    state: Arc<AtomicU8>,
}

impl Sample {
    /// Copy the particles as they are after what is queued, and map the
    /// copy.
    fn request(gpu: &Gpu, simulation: &Simulation) -> Sample {
        let size = simulation.entities().size();
        let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("evolution sample"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(simulation.entities(), 0, &staging, 0, size);
        gpu.queue.submit([encoder.finish()]);
        let state = Arc::new(AtomicU8::new(PENDING));
        let flag = Arc::clone(&state);
        staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            flag.store(if r.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
        });
        Sample { staging, state }
    }

    /// The positions once mapped (`wait`: block until then); none while
    /// still copying.
    fn poll(&self, gpu: &Gpu, wait: bool) -> Result<Option<Vec<[f32; 2]>>> {
        let poll = if wait {
            wgpu::PollType::wait_indefinitely()
        } else {
            wgpu::PollType::Poll
        };
        gpu.device
            .poll(poll)
            .map_err(|e| anyhow::anyhow!("polling the GPU: {e}"))?;
        match self.state.load(Ordering::Acquire) {
            PENDING => Ok(None),
            FAILED => Err(anyhow::anyhow!("mapping an evolution sample failed")),
            _ => {
                let positions = {
                    let data = self
                        .staging
                        .slice(..)
                        .get_mapped_range()
                        .map_err(|e| anyhow::anyhow!("reading a sample: {e}"))?;
                    data.as_chunks::<{ fluoddity_core::pack::ENTITY_SIZE }>()
                        .0
                        .iter()
                        .map(|e| {
                            let f =
                                |i: usize| f32::from_le_bytes([e[i], e[i + 1], e[i + 2], e[i + 3]]);
                            [f(0), f(4)]
                        })
                        .collect()
                };
                self.staging.unmap();
                Ok(Some(positions))
            }
        }
    }
}

/// A birth under way: where its particles go, and how much is done.
#[derive(Debug, Clone, Copy)]
struct Budding {
    slot: usize,
    centre: [f32; 2],
    radius: f32,
    seed: u32,
    /// The share of the slot's particles reborn so far.
    done: f32,
}

/// Evolution over one world.
#[derive(Debug)]
pub struct Evolver {
    /// Cell types: a lineage's slots are `lineage x types + type`.
    types: usize,
    /// The birth under way, and the share reborn a frame.
    budding: Option<Budding>,
    birth_step: f32,
    policy: Policy,
    grid: Grid,
    /// Frames per generation, and frames between the two samples.
    period: u32,
    track: u32,
    /// Frames into the generation.
    frame: u32,
    /// The two samples of this generation, requested, then read.
    first: Option<Sample>,
    second: Option<Sample>,
    first_read: Option<Vec<[f32; 2]>>,
    /// The verdicts of the samples, coming from the scoring thread.
    scoring: Option<mpsc::Receiver<Vec<Verdict>>>,
    /// The slots as the GPU holds them (baked rules), kept as children
    /// are written.
    configs: Vec<SimulationConfig>,
    /// Each slot's founder.
    founders: Vec<usize>,
    /// The scoring round each slot was last born at (none: an original).
    born: Vec<Option<u64>>,
    /// Each lineage's generations from its founder (0: the founder).
    depth: Vec<u32>,
    /// Each founder's children (depth 1) so far.
    children: Vec<u32>,
    /// The founders' names (`evolution::lineage_names`).
    names: Vec<String>,
    /// Scoring rounds so far, and births so far.
    rounds: u64,
    /// Scoring rounds since the last birth (or the start).
    quiet: u32,
    generation: u64,
    rng: Rng,
    /// The last generation's verdicts, for the host to show.
    pub verdicts: Vec<Verdict>,
}

impl Evolver {
    /// Evolution of `simulation`'s world over `desk`, a generation every
    /// `generation_seconds` at `fps`, seeded by `seed`. Reads the slots'
    /// baked rules back once (waits for the GPU); call it after the
    /// world's first frame, when the bake has run.
    pub fn new(
        simulation: &Simulation,
        desk: &Desk,
        policy: Policy,
        generation_seconds: f64,
        fps: u32,
        seed: u64,
    ) -> Result<Evolver> {
        let fps = f64::from(fps.max(1));
        let configs = simulation.read_configs()?;
        // Founders, births and scores are per lineage (a cohort, with its
        // cell types' slots).
        let slots = simulation.lineages();
        let types = simulation.cell_types().count() as usize;
        Ok(Evolver {
            types,
            budding: None,
            birth_step: (1.0 / (BIRTH_SECONDS * fps)).min(1.0) as f32,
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
            second: None,
            first_read: None,
            scoring: None,
            configs,
            founders: (0..slots).collect(),
            born: vec![None; slots],
            depth: vec![0; slots],
            children: vec![0; slots],
            names: evolution::lineage_names(seed, slots),
            rounds: 0,
            quiet: 0,
            generation: 0,
            rng: Rng::new(seed),
            verdicts: Vec::new(),
        })
    }

    /// Each slot's founder.
    pub fn founders(&self) -> &[usize] {
        &self.founders
    }

    /// Births so far.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// What `birth` is called: "A child of Velora was born", "A grandchild
    /// of Velora was born"... (`evolution::birth_words`).
    pub fn words(&self, birth: &Birth) -> String {
        let name = self
            .names
            .get(birth.founder)
            .map_or("A lineage", String::as_str);
        evolution::birth_words(name, birth.depth, birth.nth)
    }

    /// One displayed frame has passed (after its work was submitted): ask
    /// for a sample when it is time, read the samples as they come in
    /// (`wait`: block for them, headless), and once both are in score,
    /// select and, if a lineage dies, breed and respawn it. Returns the
    /// birth.
    pub fn frame(
        &mut self,
        gpu: &Gpu,
        simulation: &mut Simulation,
        wait: bool,
    ) -> Result<Option<Birth>> {
        self.frame += 1;
        self.bud(gpu, simulation);
        let birth = match self.scored(false) {
            Some(verdicts) => self.judge(gpu, simulation, verdicts)?,
            None => None,
        };
        if self.frame + self.track == self.period {
            self.first = Some(Sample::request(gpu, simulation));
        } else if self.frame == self.period {
            self.second = Some(Sample::request(gpu, simulation));
            self.frame = 0;
        }
        if self.first_read.is_none()
            && let Some(sample) = &self.first
            && let Some(positions) = sample.poll(gpu, wait)?
        {
            self.first_read = Some(positions);
            self.first = None;
        }
        if self.first_read.is_none() {
            return Ok(birth);
        }
        let Some(sample) = &self.second else {
            return Ok(birth);
        };
        let Some(second) = sample.poll(gpu, wait)? else {
            return Ok(birth);
        };
        self.second = None;
        let first = self.first_read.take().unwrap_or_default();
        self.score(simulation, first, second);
        if wait && let Some(verdicts) = self.scored(true) {
            return self.judge(gpu, simulation, verdicts);
        }
        Ok(birth)
    }

    /// Score both samples, lineage by lineage, on a thread of their own
    /// (lowered as the frame's thread is); [`Evolver::scored`] takes the
    /// verdicts.
    fn score(&mut self, simulation: &Simulation, first: Vec<[f32; 2]>, second: Vec<[f32; 2]>) {
        let n = (self.configs.len() / self.types).min(simulation.lineages());
        if first.len() != second.len() || n < 2 {
            return;
        }
        let ranges: Vec<std::ops::Range<usize>> = (0..n)
            .map(|i| {
                let r = simulation.slot_range(i);
                let e = (r.end as usize).min(first.len());
                (r.start as usize).min(e)..e
            })
            .collect();
        let grid = self.grid;
        let work = move || -> Vec<Verdict> {
            ranges
                .into_iter()
                .map(|r| {
                    evolution::score(&first[r.clone()], &second[r], TRACK_SECONDS as f32, &grid)
                })
                .collect()
        };
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("evolution scoring".to_owned())
            .spawn(move || {
                crate::priority::lower_thread_priority();
                let _ = tx.send(work());
            });
        match spawned {
            Ok(_) => self.scoring = Some(rx),
            Err(e) => tracing::warn!(error = %e, "no scoring thread: this generation is skipped"),
        }
    }

    /// The verdicts once scored (`wait`: block until then).
    fn scored(&mut self, wait: bool) -> Option<Vec<Verdict>> {
        let rx = self.scoring.as_ref()?;
        let verdicts = if wait {
            rx.recv().ok()
        } else {
            match rx.try_recv() {
                Ok(v) => Some(v),
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => None,
            }
        };
        self.scoring = None;
        verdicts
    }

    /// The next slice of a birth under way.
    fn bud(&mut self, gpu: &Gpu, simulation: &Simulation) {
        let Some(b) = &mut self.budding else { return };
        let to = (b.done + self.birth_step).min(1.0);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        simulation.respawn_part(&mut encoder, b.slot, b.centre, b.radius, b.seed, b.done..to);
        gpu.queue.submit([encoder.finish()]);
        b.done = to;
        if to >= 1.0 {
            self.budding = None;
        }
    }

    /// Given the generation's verdicts, select, and breed and respawn a
    /// child if one is due.
    fn judge(
        &mut self,
        gpu: &Gpu,
        simulation: &mut Simulation,
        verdicts: Vec<Verdict>,
    ) -> Result<Option<Birth>> {
        let n = verdicts.len();
        self.verdicts = verdicts;
        self.rounds += 1;
        let protected: Vec<bool> = self
            .born
            .iter()
            .take(n)
            .map(|b| b.is_some_and(|b| self.rounds < b + GRACE))
            .collect();
        // A world quiet for too long breeds anyway (`Policy::patience`).
        let gap = evolution::gap_for(&self.policy, self.quiet);
        let forced = gap < self.policy.gap;
        let policy = Policy { gap, ..self.policy };
        let Some(replacement) =
            evolution::select(&self.verdicts, &self.founders[..n], &protected, &policy)
        else {
            self.quiet += 1;
            tracing::debug!(
                best = format_args!(
                    "{:.2}",
                    self.verdicts.iter().map(|v| v.score).fold(0.0, f32::max)
                ),
                "generation: the world lives"
            );
            return Ok(None);
        };
        self.quiet = 0;
        // Every tissue of the parent, bred into the dead lineage's slots,
        // all turned to one new colour.
        let turn = evolution::newborn_hue_turn(&mut self.rng);
        for t in 0..self.types {
            let mut child = evolution::child(
                &self.configs[replacement.parent * self.types + t],
                &self.policy,
                &mut self.rng,
            );
            evolution::recolour(&mut child, turn);
            simulation.set_slot(replacement.dead * self.types + t, &child);
            self.configs[replacement.dead * self.types + t] = child;
        }
        let verdict = self.verdicts[replacement.parent];
        let centre = verdict.centre.unwrap_or([0.0, 0.0]);
        let radius = verdict.radius.max(0.03) * 1.5;
        let seed = self.rng.next_u64() as u32;
        // Finish a birth still under way, then start this one.
        if let Some(b) = self.budding.take() {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            simulation.respawn_part(
                &mut encoder,
                b.slot,
                b.centre,
                b.radius,
                b.seed,
                b.done..1.0,
            );
            gpu.queue.submit([encoder.finish()]);
        }
        self.budding = Some(Budding {
            slot: replacement.dead,
            centre,
            radius,
            seed,
            done: 0.0,
        });
        let founder = self.founders[replacement.parent];
        let depth = self.depth[replacement.parent] + 1;
        if depth == 1 {
            self.children[founder] += 1;
        }
        self.founders[replacement.dead] = founder;
        self.depth[replacement.dead] = depth;
        self.born[replacement.dead] = Some(self.rounds);
        self.generation += 1;
        let birth = Birth {
            generation: self.generation,
            dead: replacement.dead,
            parent: replacement.parent,
            founder: self.founders[replacement.parent],
            scores: (self.verdicts[replacement.dead].score, verdict.score),
            depth,
            nth: self.children[founder],
        };
        tracing::info!(
            generation = birth.generation,
            dead = birth.dead,
            parent = birth.parent,
            founder = birth.founder,
            forced,
            dead_score = format_args!("{:.2}", birth.scores.0),
            parent_score = format_args!("{:.2}", birth.scores.1),
            "birth"
        );
        Ok(Some(birth))
    }
}
