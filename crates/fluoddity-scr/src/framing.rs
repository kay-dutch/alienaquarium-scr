//! Framing in the saver: count the particles every few seconds (on the
//! GPU, read back without stalling), find the heaviest bodies, and ease
//! the world's shift to put them on the thirds (`fluoddity_core::framing`).

use anyhow::Result;
use fluoddity_core::desk::Desk;
use fluoddity_core::framing::{self, Framer, Mood, Point};
use fluoddity_gpu::{Probe, Simulation};

/// Seconds between counts.
const PROBE_SECONDS: f64 = 4.0;

/// Density grid cells per side, in canvas texels (as the survey's).
const CELL: u32 = 4;

/// The framing of one world.
#[derive(Debug)]
pub struct Framing {
    framer: Framer,
    points: Vec<Point>,
    probe: Probe,
    entities: u32,
    /// Whether the world wraps (otherwise nothing moves).
    wrap: bool,
    /// Seconds until the next count.
    until_probe: f64,
}

impl Framing {
    /// The framing of `simulation`'s world over `desk`, preferring `mood`.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        simulation: &Simulation,
        desk: &Desk,
        mood: Mood,
    ) -> Framing {
        let grid = desk.canvas.map(|c| (c / CELL).max(1));
        Framing {
            framer: Framer::new(fluoddity_core::sizing::world_half_extent(desk.canvas)),
            points: framing::points(desk, mood),
            probe: Probe::new(device, queue, simulation, grid),
            entities: desk.entities,
            wrap: false,
            until_probe: PROBE_SECONDS,
        }
    }

    /// A new world starts: no shift; framed only when it wraps.
    pub fn reset(&mut self, wrap: bool) {
        self.framer = Framer::new(self.framer.half);
        self.wrap = wrap;
        self.until_probe = PROBE_SECONDS;
    }

    /// `dt` seconds on: count when it is time, aim when a count is in
    /// (`wait`: block for it, for headless runs), and ease.
    pub fn step(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        dt: f64,
        wait: bool,
    ) -> Result<()> {
        if !self.wrap {
            return Ok(());
        }
        self.until_probe -= dt;
        if self.until_probe <= 0.0 && !self.probe.is_pending() {
            self.probe.request(device, queue);
            self.until_probe = PROBE_SECONDS;
        }
        if let Some(density) = self.probe.poll(device, wait)? {
            let focuses = framing::focuses_of(&density, self.entities, self.framer.half, self.wrap);
            let aim = self.framer.aim(&focuses, &self.points);
            tracing::debug!(
                ?aim,
                point = ?self.framer.point(),
                target = ?self.framer.target,
                bodies = focuses.len(),
                "framing"
            );
        }
        self.framer.step(dt);
        Ok(())
    }

    /// The shift to draw with.
    pub fn shift(&self) -> [f32; 2] {
        self.framer.shift.map(|s| s as f32)
    }
}
