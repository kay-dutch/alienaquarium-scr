//! Fluoddity as a screensaver: the app. For now the headless `--dump`;
//! windows and the screensaver shell come from Matrix Dreams later.

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use fluoddity_core::display::{Look, View};
use fluoddity_gpu::display::Mode;
use fluoddity_gpu::{Display, Gpu, Offscreen, Simulation};

/// What the view draws.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum ViewMode {
    /// One sprite per particle (upstream's default).
    Particles,
    /// The trail field.
    Trail,
}

/// Fluoddity, aphid91's particle simulation, as a screensaver.
#[derive(Debug, Parser)]
#[command(version)]
struct Cli {
    /// Render `--seconds` at `--fps` and save the last frame as a PNG.
    #[arg(long, value_name = "FILE")]
    dump: Option<PathBuf>,

    /// The preset (a shipped file's name, any case).
    #[arg(long, default_value = "Starcrossed")]
    preset: String,

    /// List the shipped presets and exit.
    #[arg(long)]
    list: bool,

    /// Size in points, WIDTHxHEIGHT.
    #[arg(long, default_value = "1920x1080", value_parser = parse_size)]
    size: [u32; 2],

    /// Pixels per point, as on a Retina display (2).
    #[arg(long, default_value_t = 1.0)]
    scale: f64,

    /// Points per canvas texel: the simulation's resolution (the
    /// particle count follows, at upstream's density).
    #[arg(long, default_value_t = 2.0)]
    texel: f64,

    /// Simulated time, in displayed frames' worth of seconds.
    #[arg(long, default_value_t = 20.0)]
    seconds: f64,

    /// Displayed frames per second.
    #[arg(long, default_value_t = 30.0)]
    fps: f64,

    /// Physics sub-steps per displayed frame.
    #[arg(long, default_value_t = 10)]
    steps: u32,

    /// Motion blur: renders averaged per frame (1 = none).
    #[arg(long, default_value_t = 1)]
    blur: u32,

    /// What to draw.
    #[arg(long, value_enum, default_value = "particles")]
    view: ViewMode,

    /// Linear exposure before the tone curve.
    #[arg(long, default_value_t = Look::default().brightness)]
    brightness: f32,

    /// No bloom.
    #[arg(long)]
    no_bloom: bool,
}

/// `WIDTHxHEIGHT`.
fn parse_size(s: &str) -> Result<[u32; 2], String> {
    let (w, h) = s.split_once('x').ok_or("expected WIDTHxHEIGHT")?;
    let w: u32 = w.parse().map_err(|e| format!("{e}"))?;
    let h: u32 = h.parse().map_err(|e| format!("{e}"))?;
    if w == 0 || h == 0 {
        return Err("size must not be zero".into());
    }
    Ok([w, h])
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,wgpu_core=warn,wgpu_hal=warn,naga=warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    if cli.list {
        for p in fluoddity_core::preset::shipped() {
            tracing::info!(category = p.category, name = p.name, notes = %p.saved.notes);
        }
        return Ok(());
    }
    let Some(path) = &cli.dump else {
        bail!("only --dump and --list for now");
    };
    dump(&cli, path)
}

/// `--dump`: run the preset headless and save the last frame.
fn dump(cli: &Cli, path: &std::path::Path) -> Result<()> {
    let preset = fluoddity_core::preset::find(&cli.preset)
        .with_context(|| format!("no preset {:?} (see --list)", cli.preset))?;
    let config = &preset.saved.configs[0];
    let points = cli.size.map(f64::from);
    let (canvas, entities) = fluoddity_core::sizing::for_desk(points, cli.texel);
    let pixels = points.map(|p| (p * cli.scale).round() as u32);
    let frames = (cli.seconds * cli.fps).round().max(1.0) as u32;
    let look = Look {
        brightness: cli.brightness,
        bloom: !cli.no_bloom,
        motion_blur_samples: cli.blur,
        ..Look::default()
    };
    tracing::info!(
        preset = preset.name,
        ?canvas,
        entities,
        ?pixels,
        frames,
        steps = cli.steps,
        "dump"
    );

    let gpu = Gpu::headless()?;
    let mut simulation = Simulation::new(
        &gpu.device,
        &gpu.queue,
        config,
        preset.saved.world,
        canvas,
        entities,
    );
    let target = Offscreen::new(&gpu, pixels);
    let mut display = Display::new(
        &gpu.device,
        &gpu.queue,
        pixels,
        fluoddity_gpu::offscreen::DUMP_FORMAT,
    );
    display.mode = match cli.view {
        ViewMode::Particles => Mode::Particles,
        ViewMode::Trail => Mode::Trail,
    };
    let view = View::of_rect(
        canvas,
        pixels,
        [0.0, 0.0],
        fluoddity_core::sizing::world_half_extent(canvas).map(|e| e as f32),
    );

    let start = Instant::now();
    for _ in 0..frames {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        fluoddity_gpu::frame::frame(
            &mut encoder,
            &mut simulation,
            &mut display,
            &view,
            &look,
            cli.steps,
            target.view(),
        );
        gpu.queue.submit([encoder.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| anyhow::anyhow!("waiting for the GPU: {e}"))?;
    }
    let elapsed = start.elapsed();
    tracing::info!(
        ms_per_frame = elapsed.as_secs_f64() * 1000.0 / f64::from(frames),
        "rendered"
    );
    target.save_png(&gpu, path)?;
    tracing::info!(path = %path.display(), "saved");
    Ok(())
}
