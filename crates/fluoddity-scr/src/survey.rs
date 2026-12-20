//! `--survey`: run presets headless and measure how alive they look, for
//! ranking presets and, later, for finding creatures in new rules.
//!
//! For each preset, from its start, at each `--at` moment: the frame is
//! saved as `<name>-<t>s.png`; the frame verdict is measured against the
//! frame before it; and the bodies in the particle positions are followed
//! over the half second before the moment. One row per preset and moment
//! goes to `survey.csv`.

use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use fluoddity_core::config::Boundary;
use fluoddity_core::desk::Desk;
use fluoddity_core::metrics::{
    self, BodyStats, CreatureSize, Density, FrameStats, Probe, Segmentation,
};
use fluoddity_core::palette::{Kind, Palette};
use fluoddity_core::preset::Preset;
use fluoddity_gpu::frame::{Screen, frame};
use fluoddity_gpu::offscreen::DUMP_FORMAT;
use fluoddity_gpu::{Display, Gpu, Offscreen, Simulation};

/// Density grid cells per side, in canvas texels.
const CELL: u32 = 4;
/// Seconds over which bodies are followed.
const TRACK_SECONDS: f64 = 0.5;
/// Seconds over which a frame's drift (slow change of shape) is measured.
const DRIFT_SECONDS: f64 = 5.0;
/// Probe downsampling of the frame.
const PROBE_FACTOR: usize = 4;

/// What a survey run needs from the command line.
#[derive(Debug)]
pub struct Options<'a> {
    /// The world.
    pub desk: &'a Desk,
    /// Frame size in pixels.
    pub pixels: [u32; 2],
    /// Sub-steps per frame.
    pub steps: u32,
    /// Where grid-start presets place their cohorts.
    pub layout: fluoddity_core::layout::Layout,
    /// Frames per second (the moments count in frames at this rate).
    pub fps: u32,
    /// The moments, in seconds, ascending.
    pub at: Vec<f64>,
    /// How frames are finished.
    pub look: fluoddity_core::display::Look,
    /// Save the frame of the last moment only (searches: thousands of
    /// candidates).
    pub last_frame_only: bool,
    /// Palettes of this kind, the n-th preset's from this seed plus n;
    /// none: the rainbow.
    pub palette: Option<(Kind, u64)>,
    /// Other species in every preset's world.
    pub with: &'a [&'a Preset],
}

/// The positions' density and segmentation at one sample.
struct Sample {
    density: Density,
    segments: Segmentation,
}

/// Run `presets` and write frames and `survey.csv` into `dir`.
pub fn run(presets: &[&Preset], options: &Options<'_>, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let desk = options.desk;
    let gpu = Gpu::headless()?;
    let first = presets.first().context("no presets to survey")?;
    let mut simulation = Simulation::new(
        &gpu.device,
        &gpu.queue,
        &first.saved.configs[0],
        first.saved.world,
        desk.canvas,
        desk.entities,
    );
    simulation.set_layout(options.layout);
    let mut display = Display::new(&gpu.device, &gpu.queue, options.pixels, DUMP_FORMAT);
    let target = Offscreen::new(&gpu, options.pixels);
    let view = desk.view(0, options.pixels);
    let grid = [
        (desk.canvas[0] / CELL) as usize,
        (desk.canvas[1] / CELL) as usize,
    ];
    let cells = grid[0] * grid[1];
    let mean = desk.entities as f32 / cells as f32;
    let enter = (3.0 * mean).ceil() as u32;
    let stay = (1.5 * mean).ceil() as u32;
    let size = CreatureSize {
        min: 40,
        max: (desk.entities / 30).max(41),
        moving: 2.0,
    };
    let half = fluoddity_core::sizing::world_half_extent(desk.canvas).map(|e| e as f32);
    let track_frames = (TRACK_SECONDS * f64::from(options.fps)).round().max(1.0) as u32;
    tracing::info!(
        presets = presets.len(),
        moments = ?options.at,
        ?grid,
        enter,
        stay,
        creature = ?size,
        "survey"
    );

    let mut csv = String::from(
        "category,preset,seconds,fill,blowout,motion,structure,verdict,frame_score,\
         bodies,bound,largest,persistence,speed,compactness,creature_score,\
         colour,detail,big,nuclei,taste,taste_score,drift,organism,solidity\n",
    );
    let started = Instant::now();
    for (n, preset) in presets.iter().enumerate() {
        let t0 = Instant::now();
        // The preset's own cell types, else one (upstream's world).
        let types = preset.saved.cell_types.unwrap_or_default();
        if simulation.cell_types() != types {
            simulation.set_cell_types(types);
        }
        simulation.set_species(
            &fluoddity_core::ecosystem::species(preset, options.with),
            preset.saved.world,
        );
        display.palette = options
            .palette
            .map(|(kind, seed)| Palette::draw(kind, seed.wrapping_add(n as u64), 12.0));
        if let Some(palette) = &display.palette {
            tracing::info!(preset = preset.name, palette = palette.name, "palette");
        }
        let wrap = preset.saved.world.boundary == Boundary::Wrap;
        let mut frame_no = 0u32;
        for &seconds in &options.at {
            let at = (seconds * f64::from(options.fps)).round().max(2.0) as u32;
            let track_from = at.saturating_sub(track_frames).max(1);
            // The frame DRIFT_SECONDS before, for drift.
            let early_at = at
                .saturating_sub((DRIFT_SECONDS * f64::from(options.fps)) as u32)
                .max(1)
                .min(track_from);
            advance(
                &gpu,
                &mut simulation,
                options.steps,
                &mut frame_no,
                early_at,
            )?;
            let early = render(&gpu, &mut simulation, &mut display, &target, &view, options)?;
            frame_no += 1;
            advance(
                &gpu,
                &mut simulation,
                options.steps,
                &mut frame_no,
                track_from,
            )?;
            let a = sample(&simulation, half, grid, enter, stay, wrap)?;
            advance(&gpu, &mut simulation, options.steps, &mut frame_no, at - 1)?;
            let before = render(&gpu, &mut simulation, &mut display, &target, &view, options)?;
            frame_no += 1;
            let rgba = render_rgba(&gpu, &mut simulation, &mut display, &target, &view, options)?;
            frame_no += 1;
            let b = sample(&simulation, half, grid, enter, stay, wrap)?;
            let probe = Probe::from_rgba(
                &rgba,
                options.pixels[0] as usize,
                options.pixels[1] as usize,
                PROBE_FACTOR,
            );
            let fs = metrics::frame_stats(&probe, Some(&before), Some(&early));
            let tracks = metrics::track(
                &a.segments,
                &a.density.cell_of,
                &b.segments,
                &b.density.cell_of,
                grid,
                wrap,
            );
            let dt = (frame_no - track_from) as f32 / options.fps as f32;
            let bs = metrics::body_stats(&a.segments, &tracks, dt, desk.entities, cells, size);
            let name = format!("{}-{}s.png", preset.name, seconds);
            let last = options.at.last() == Some(&seconds);
            if last || !options.last_frame_only {
                image::save_buffer(
                    dir.join(&name),
                    &rgba,
                    options.pixels[0],
                    options.pixels[1],
                    image::ExtendedColorType::Rgba8,
                )
                .with_context(|| format!("writing {name}"))?;
            }
            let colour = metrics::colourfulness(&rgba);
            let detail = metrics::detail(
                &rgba,
                options.pixels[0] as usize,
                options.pixels[1] as usize,
            );
            row(&mut csv, preset, seconds, &fs, &bs, colour, detail);
            tracing::info!(
                preset = preset.name,
                seconds,
                verdict = ?fs.verdict,
                frame_score = format_args!("{:.3}", fs.score),
                bodies = bs.bodies,
                persistence = format_args!("{:.2}", bs.persistence),
                creature = format_args!("{:.3}", bs.score),
                "measured"
            );
        }
        tracing::info!(
            preset = preset.name,
            s = format_args!("{:.1}", t0.elapsed().as_secs_f64()),
            "preset done"
        );
    }
    std::fs::write(dir.join("survey.csv"), csv).context("writing survey.csv")?;
    tracing::info!(
        presets = presets.len(),
        minutes = format_args!("{:.1}", started.elapsed().as_secs_f64() / 60.0),
        dir = %dir.display(),
        "survey done"
    );
    Ok(())
}

/// Run simulation-only frames until frame `to`.
fn advance(
    gpu: &Gpu,
    simulation: &mut Simulation,
    steps: u32,
    frame_no: &mut u32,
    to: u32,
) -> Result<()> {
    while *frame_no < to {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        simulation.run_frame(&mut encoder, steps, |_| false, |_, _, _| {});
        gpu.queue.submit([encoder.finish()]);
        *frame_no += 1;
        // Keep at most a few frames queued (see `--bench`).
        if frame_no.is_multiple_of(4) {
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|e| anyhow::anyhow!("waiting for the GPU: {e}"))?;
        }
    }
    Ok(())
}

/// One CSV row.
fn row(
    csv: &mut String,
    preset: &Preset,
    seconds: f64,
    f: &FrameStats,
    b: &BodyStats,
    colour: f32,
    detail: f32,
) {
    let _ = writeln!(
        csv,
        "{},{},{},{:.4},{:.4},{:.5},{:.4},{:?},{:.4},{},{:.4},{:.4},{:.4},{:.3},{:.4},{:.4},\
         {:.1},{:.3},{},{:.2},{:.4},{:.4},{:.4},{:.4},{:.4}",
        preset.category,
        preset.name,
        seconds,
        f.fill,
        f.blowout,
        f.motion,
        f.structure,
        f.verdict,
        f.score,
        b.bodies,
        b.bound,
        b.largest,
        b.persistence,
        b.speed,
        b.compactness,
        b.score,
        colour,
        detail,
        b.big,
        b.nuclei,
        b.taste,
        metrics::taste_score(f, b, colour, detail),
        f.drift,
        b.organism,
        b.solidity
    );
}

/// The particles' density and bodies now.
fn sample(
    simulation: &Simulation,
    half: [f32; 2],
    grid: [usize; 2],
    enter: u32,
    stay: u32,
    wrap: bool,
) -> Result<Sample> {
    let positions = simulation.read_positions()?;
    let density = metrics::density(&positions, half, grid[0], grid[1]);
    let segments = metrics::segment(&density, enter, stay, 40, wrap);
    Ok(Sample { density, segments })
}

/// Run one displayed frame and return its probe.
fn render(
    gpu: &Gpu,
    simulation: &mut Simulation,
    display: &mut Display,
    target: &Offscreen,
    view: &fluoddity_core::display::View,
    options: &Options<'_>,
) -> Result<Probe> {
    let rgba = render_rgba(gpu, simulation, display, target, view, options)?;
    Ok(Probe::from_rgba(
        &rgba,
        options.pixels[0] as usize,
        options.pixels[1] as usize,
        PROBE_FACTOR,
    ))
}

/// Run one displayed frame and read it back.
fn render_rgba(
    gpu: &Gpu,
    simulation: &mut Simulation,
    display: &mut Display,
    target: &Offscreen,
    view: &fluoddity_core::display::View,
    options: &Options<'_>,
) -> Result<Vec<u8>> {
    let mut screens = [Screen {
        display,
        view: *view,
        target: target.view(),
    }];
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    frame(
        &mut encoder,
        simulation,
        &mut screens,
        &options.look,
        options.steps,
    );
    gpu.queue.submit([encoder.finish()]);
    target.read(gpu)
}
