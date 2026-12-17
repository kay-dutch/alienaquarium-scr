//! Fluoddity as a screensaver: windows, the GPU simulation, and the
//! screensaver shell.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod cli;
mod power;
mod present;
mod priority;

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use clap::Parser;
use fluoddity_core::desk::{Desk, Rect};
use fluoddity_core::preset::Preset;
use fluoddity_gpu::display::Mode as ViewMode;
use fluoddity_gpu::frame::{Screen, frame};
use fluoddity_gpu::offscreen::DUMP_FORMAT;
use fluoddity_gpu::{Display, Gpu, Offscreen, Simulation};

use cli::{Cli, Mode, ViewArg};

fn init_logging() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("FLUODDITY_LOG").unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new(
                    "info,wgpu=warn,wgpu_core=warn,wgpu_hal=warn,naga=warn",
                )
            }),
        )
        .with_writer(std::io::stderr)
        .with_target(false)
        .compact()
        .init();
    // A panic would otherwise vanish with the missing console.
    std::panic::set_hook(Box::new(|info| {
        tracing::error!(%info, "panic");
    }));
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        args = ?std::env::args().skip(1).collect::<Vec<_>>(),
        "fluoddity-scr starting"
    );
}

/// The desktop of `--screens` (in points), or one screen of `--size`.
fn desk(cli: &Cli) -> Desk {
    let screens = match &cli.screens {
        Some(screens) => screens
            .iter()
            .map(|&(x, y, w, h)| Rect::new(x, y, w, h))
            .collect(),
        None => vec![Rect::new(
            0.0,
            0.0,
            f64::from(cli.size.0),
            f64::from(cli.size.1),
        )],
    };
    Desk::new(screens, cli.texel)
}

fn view_mode(cli: &Cli) -> ViewMode {
    match cli.view {
        ViewArg::Particles => ViewMode::Particles,
        ViewArg::Trail => ViewMode::Trail,
    }
}

/// Wait for the GPU to finish what it was given.
fn wait(gpu: &Gpu) -> Result<()> {
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| anyhow!("waiting for the GPU: {e}"))?;
    Ok(())
}

/// `--dump`: run `--seconds` of the preset headless over one screen of
/// `--size` or the desktop of `--screens` (one simulation, each screen
/// drawn where it sits), and save the last frame.
fn dump(cli: &Cli, preset: &Preset, path: &Path) -> Result<()> {
    let scale = cli.scale.clamp(0.25, 8.0);
    let desk = desk(cli);
    let px = |v: f64| (v * scale).round() as i64;
    let b = desk.bounds;
    let (width, height) = (px(b.w).max(1) as u32, px(b.h).max(1) as u32);
    let frames = (cli.seconds * f64::from(cli.fps)).round().max(1.0) as u32;
    let look = cli.look();
    tracing::info!(
        preset = preset.name,
        canvas = ?desk.canvas,
        entities = desk.entities,
        screens = desk.screens.len(),
        frames,
        steps = cli.steps,
        "dump"
    );

    let gpu = Gpu::headless()?;
    let mut simulation = Simulation::new(
        &gpu.device,
        &gpu.queue,
        &preset.saved.configs[0],
        preset.saved.world,
        desk.canvas,
        desk.entities,
    );
    let mut outputs: Vec<(Display, Offscreen, [u32; 2], [usize; 2])> = desk
        .screens
        .iter()
        .map(|r| {
            let size = [px(r.w).max(1) as u32, px(r.h).max(1) as u32];
            let mut display = Display::new(&gpu.device, &gpu.queue, size, DUMP_FORMAT);
            display.mode = view_mode(cli);
            let at = [px(r.x - b.x) as usize, px(r.y - b.y) as usize];
            (display, Offscreen::new(&gpu, size), size, at)
        })
        .collect();

    let started = Instant::now();
    for _ in 0..frames {
        let mut screens: Vec<Screen<'_>> = outputs
            .iter_mut()
            .enumerate()
            .map(|(i, (display, target, size, _))| Screen {
                display,
                view: desk.view(i, *size),
                target: target.view(),
            })
            .collect();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        frame(
            &mut encoder,
            &mut simulation,
            &mut screens,
            &look,
            cli.steps,
        );
        gpu.queue.submit([encoder.finish()]);
        wait(&gpu)?;
    }
    let ms = started.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);

    let mut picture = vec![0u8; width as usize * height as usize * 4];
    for (_, target, size, at) in &outputs {
        let rgba = target.read(&gpu)?;
        for (y, row) in rgba.chunks_exact(size[0] as usize * 4).enumerate() {
            let start = ((at[1] + y) * width as usize + at[0]) * 4;
            let end = (start + row.len()).min(picture.len());
            picture[start..end].copy_from_slice(&row[..end - start]);
        }
    }
    image::save_buffer(
        path,
        &picture,
        width,
        height,
        image::ExtendedColorType::Rgba8,
    )
    .with_context(|| format!("writing {}", path.display()))?;
    tracing::info!(
        path = %path.display(),
        width,
        height,
        ms_per_frame = format_args!("{ms:.2}"),
        "wrote dump"
    );
    Ok(())
}

/// `--bench`: `frames` frames of one screen of `--size` (at `--scale`)
/// offscreen, back to back after a warm-up, timed on the wall clock once
/// the GPU has finished them all.
fn bench(cli: &Cli, preset: &Preset, frames: u32) -> Result<()> {
    let desk = desk(cli);
    let r = desk.screens[0];
    let scale = cli.scale.clamp(0.25, 8.0);
    let size = [
        (r.w * scale).round().max(1.0) as u32,
        (r.h * scale).round().max(1.0) as u32,
    ];
    let look = cli.look();
    let gpu = Gpu::headless()?;
    let mut simulation = Simulation::new(
        &gpu.device,
        &gpu.queue,
        &preset.saved.configs[0],
        preset.saved.world,
        desk.canvas,
        desk.entities,
    );
    let mut display = Display::new(&gpu.device, &gpu.queue, size, DUMP_FORMAT);
    display.mode = view_mode(cli);
    let target = Offscreen::new(&gpu, size);
    let view = desk.view(0, size);
    let mut run = |n: u32| -> Result<()> {
        for _ in 0..n {
            let mut screens = [Screen {
                display: &mut display,
                view,
                target: target.view(),
            }];
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            frame(
                &mut encoder,
                &mut simulation,
                &mut screens,
                &look,
                cli.steps,
            );
            gpu.queue.submit([encoder.finish()]);
        }
        wait(&gpu)
    };
    // Warm up (pipelines, the GPU's clocks), and let the world fill in.
    run(60)?;
    let started = Instant::now();
    run(frames)?;
    let per = started.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);
    tracing::info!(
        preset = preset.name,
        width = size[0],
        height = size[1],
        canvas = ?desk.canvas,
        entities = desk.entities,
        steps = cli.steps,
        blur = look.motion_blur_samples,
        bloom = look.bloom,
        frames,
        ms_per_frame = format_args!("{per:.3}"),
        "bench"
    );
    Ok(())
}

fn main() -> Result<()> {
    init_logging();
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let (mode, cli) = match cli::windows_saver_args(&raw) {
        Some(mode) => {
            // The screensaver host passes only /s, /p or /c; the user's
            // options come from the registry.
            let saved = present::saved_args();
            let args = std::iter::once("fluoddity-scr".to_string()).chain(saved);
            (mode, Cli::parse_from(args))
        }
        None => {
            let cli = Cli::parse();
            (cli.mode(), cli)
        }
    };
    let presets = fluoddity_core::preset::shipped();
    if cli.list {
        for p in &presets {
            tracing::info!(category = p.category, name = p.name, notes = %p.saved.notes, "preset");
        }
        return Ok(());
    }
    let index = presets
        .iter()
        .position(|p| p.name.eq_ignore_ascii_case(&cli.preset))
        .with_context(|| format!("no preset {:?} (see --list)", cli.preset))?;
    match mode {
        Mode::Configure { parent } => {
            // Settings come with the showcase (M5).
            let _ = parent;
            tracing::info!("no settings yet");
            Ok(())
        }
        Mode::Dump { path } => dump(&cli, &presets[index], &path),
        Mode::Bench(frames) => bench(&cli, &presets[index], frames),
        mode => app::run(app::Options {
            mode,
            look: cli.look(),
            view: view_mode(&cli),
            steps: cli.steps,
            fps: cli.fps,
            texel: cli.texel,
            exit_after: cli.exit_after(),
            size: cli.size,
            preset: index,
            presets,
        }),
    }
}
