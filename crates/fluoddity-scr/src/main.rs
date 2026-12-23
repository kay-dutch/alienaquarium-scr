//! Fluoddity as a screensaver: windows, the GPU simulation, and the
//! screensaver shell.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod cli;
mod configure;
mod power;
mod present;
mod survey;

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use clap::Parser;
use fluoddity_core::desk::{Desk, Rect};
use fluoddity_core::ecosystem;
use fluoddity_core::framing::Mood;
use fluoddity_core::palette::{Kind, Palette};
use fluoddity_core::preset::Preset;
use fluoddity_gpu::display::Mode as ViewMode;
use fluoddity_gpu::frame::{Screen, frame};
use fluoddity_gpu::offscreen::DUMP_FORMAT;
use fluoddity_gpu::show::{Output, Show, ShowOptions};
use fluoddity_gpu::{Display, Gpu, Offscreen, Simulation};

use cli::{Cli, Mode, ViewArg};
use fluoddity_core::settings::{PaletteChoice, Play, Settings};

/// Log lines go to stderr and to `alien-aquarium.log` beside the settings
/// file (`%APPDATA%\AlienAquarium` on Windows, whose build has no
/// console). Runs append; the file starts over past 1 MB. From
/// matrixdreams-scr (portions copyright (c) 2026 kay-dutch, MIT).
#[derive(Clone)]
struct Tee {
    file: Option<std::sync::Arc<std::sync::Mutex<std::fs::File>>>,
}

/// The log file's name, beside the settings (the installer's uninstaller
/// deletes it by this name).
const LOG_FILE: &str = "alien-aquarium.log";

impl Tee {
    fn open() -> Tee {
        let file = Settings::path()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .and_then(|dir| {
                std::fs::create_dir_all(&dir).ok()?;
                let path = dir.join(LOG_FILE);
                let too_big = std::fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20);
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(!too_big)
                    .truncate(too_big)
                    .write(true)
                    .open(path)
                    .ok()
            })
            .map(|f| std::sync::Arc::new(std::sync::Mutex::new(f)));
        Tee { file }
    }
}

impl std::io::Write for Tee {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        if let Some(file) = &self.file
            && let Ok(mut f) = file.lock()
        {
            let _ = f.write_all(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Some(file) = &self.file
            && let Ok(mut f) = file.lock()
        {
            let _ = f.flush();
        }
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Tee {
    type Writer = Tee;

    fn make_writer(&'a self) -> Tee {
        self.clone()
    }
}

fn init_logging() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("FLUODDITY_LOG").unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new(
                    "info,wgpu=warn,wgpu_core=warn,wgpu_hal=warn,naga=warn",
                )
            }),
        )
        .with_writer(Tee::open())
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
    Desk::new(screens, cli.tool_texel())
}

/// The product's name, on the title card.
pub(crate) const NAME: &str = "Alien Aquarium";

/// The cell types the command line asks for (`--cell-types`), their rules
/// from `--seed`.
fn cell_types(cli: &Cli) -> fluoddity_core::celltypes::CellTypes {
    fluoddity_core::celltypes::CellTypes {
        types: cli.cell_types,
        seed: cli.seed,
        ..fluoddity_core::celltypes::CellTypes::default()
    }
}

/// A seed from the clock, for what should differ from run to run.
pub(crate) fn clock_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64)
}

/// The kind of palette and the first one's seed (`--palette-seed`, else
/// the clock), or none for the rainbow.
fn palette_choice(settings: &Settings, cli: &Cli) -> Option<(Kind, u64)> {
    settings
        .palette_kind()
        .map(|kind| (kind, cli.palette_seed.unwrap_or_else(clock_seed)))
}

/// The survey's and search's palette: the rainbow unless `--palette` says
/// otherwise (their measures, colourfulness among them, compare runs).
fn tool_palette(cli: &Cli) -> Option<(Kind, u64)> {
    let rainbow = Settings {
        palette: PaletteChoice::Rainbow,
        ..Settings::default()
    };
    palette_choice(&cli.settings(rainbow), cli)
}

/// The framing's mood, or none for no framing.
fn framing_mood(settings: &Settings) -> Option<Mood> {
    settings.mood()
}

fn view_mode(cli: &Cli) -> ViewMode {
    match cli.view {
        ViewArg::Particles => ViewMode::Particles,
        ViewArg::Trail => ViewMode::Trail,
    }
}

/// The 1-minute load average, where the platform has one. Over about 4,
/// other work skews GPU timings by more than most changes gain.
fn load_average() -> Option<f64> {
    #[cfg(unix)]
    {
        let mut load = [0f64; 3];
        // SAFETY: `load` has room for the 1 value asked for.
        let n = unsafe { libc::getloadavg(load.as_mut_ptr(), 1) };
        (n == 1).then_some(load[0])
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// The survey's options from the command line.
fn survey_options<'a>(
    cli: &Cli,
    desk: &'a Desk,
    with: &'a [&'a Preset],
    last_frame_only: bool,
) -> survey::Options<'a> {
    let scale = cli.scale.clamp(0.25, 8.0);
    let r = desk.screens[0];
    let pixels = [
        (r.w * scale).round().max(1.0) as u32,
        (r.h * scale).round().max(1.0) as u32,
    ];
    let mut at = cli.at.clone();
    at.sort_by(f64::total_cmp);
    survey::Options {
        desk,
        pixels,
        steps: cli.tool_steps(),
        layout: cli.layout.into(),
        fps: cli.fps.unwrap_or(30),
        at,
        look: cli.look(),
        last_frame_only,
        palette: tool_palette(cli),
        with,
    }
}

/// `--search`: write `--candidates` new presets into DIR/presets and
/// survey them into DIR, keeping the last moment's frame of each.
fn search(cli: &Cli, presets: &[Preset], dir: &Path) -> Result<()> {
    use fluoddity_core::search::{Kind, Rng, candidate_with};
    let names: Vec<String> = match &cli.from {
        Some(names) => names.clone(),
        None => fluoddity_core::showcase::FAVOURITES
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
    };
    let parents: Vec<&Preset> = names
        .iter()
        .map(|n| {
            presets
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(n))
                .with_context(|| format!("no preset {n:?} (see --list)"))
        })
        .collect::<Result<_>>()?;
    let mut rng = Rng::new(cli.seed);
    let out = dir.join("presets");
    std::fs::create_dir_all(&out).with_context(|| format!("creating {}", out.display()))?;
    let candidates: Vec<Preset> = (0..cli.candidates)
        .map(|i| {
            let parent = parents[rng.below(parents.len())];
            if cli.cell_types > 1 {
                // A parent with fresh cell types: a new second rule, its
                // mutation and ridge threshold drawn.
                let mut saved = parent.saved.clone();
                let types = fluoddity_core::celltypes::CellTypes {
                    types: cli.cell_types,
                    seed: rng.next_u64(),
                    amount: 0.2 + 0.3 * rng.unit(),
                    enter: (1.15 + 0.25 * rng.unit()) as f32,
                    ..fluoddity_core::celltypes::CellTypes::default()
                };
                saved.cell_types = Some(types);
                saved.notes = format!(
                    "{} with cell types ({} {}).",
                    parent.name, parent.category, cli.cell_types
                );
                let name = format!("c{}-{i:04}-{}", cli.seed, parent.name);
                let json =
                    serde_json::to_string_pretty(&fluoddity_core::preset::to_document(&saved))?;
                std::fs::write(out.join(format!("{name}.json")), json)
                    .with_context(|| format!("writing {name}.json"))?;
                return Ok(Preset {
                    category: "Found".to_owned(),
                    name,
                    saved,
                });
            }
            if cli.pairs {
                // Another parent: a different species.
                let mut other = parents[rng.below(parents.len())];
                for _ in 0..8 {
                    if other.name != parent.name || parents.len() < 2 {
                        break;
                    }
                    other = parents[rng.below(parents.len())];
                }
                let saved = ecosystem::pair(parent, other);
                let name = format!("e{}-{i:04}-{}+{}", cli.seed, parent.name, other.name);
                let json =
                    serde_json::to_string_pretty(&fluoddity_core::preset::to_document(&saved))?;
                std::fs::write(out.join(format!("{name}.json")), json)
                    .with_context(|| format!("writing {name}.json"))?;
                return Ok(Preset {
                    category: "Found".to_owned(),
                    name,
                    saved,
                });
            }
            let kind = if rng.unit() < cli.fresh {
                Kind::Fresh
            } else if cli.variants {
                Kind::Variant
            } else {
                Kind::Mutant
            };
            let saved = candidate_with(
                parent,
                kind,
                cli.amount.unwrap_or(fluoddity_core::search::VARIANT_AMOUNT),
                &mut rng,
            );
            let name = format!(
                "s{}-{:04}-{}-{}",
                cli.seed,
                i,
                match kind {
                    Kind::Fresh => "fresh",
                    Kind::Mutant => "mutant",
                    Kind::Variant => "variant",
                },
                parent.name
            );
            let json = serde_json::to_string_pretty(&fluoddity_core::preset::to_document(&saved))?;
            std::fs::write(out.join(format!("{name}.json")), json)
                .with_context(|| format!("writing {name}.json"))?;
            Ok(Preset {
                category: "Found".to_owned(),
                name,
                saved,
            })
        })
        .collect::<Result<_>>()?;
    tracing::info!(
        candidates = candidates.len(),
        parents = parents.len(),
        seed = cli.seed,
        "search"
    );
    let chosen: Vec<&Preset> = candidates.iter().collect();
    let desk = desk(cli);
    survey::run(&chosen, &survey_options(cli, &desk, &[], true), dir)
}

/// A positive, finite number of seconds as a duration (at most a day).
fn secs(v: f64) -> Option<std::time::Duration> {
    (v.is_finite() && v > 0.0).then(|| std::time::Duration::from_secs_f64(v.min(86_400.0)))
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
/// Where a headless run's pictures go.
enum Out<'a> {
    /// The last frame, as a PNG.
    Png(&'a Path),
    /// Every frame, raw BGRA, to a file or (`-`) standard output.
    Record(&'a Path),
}

/// What a headless run plays.
struct Plan {
    playlist: Vec<Preset>,
    interval: Option<std::time::Duration>,
    /// The tour's seed (the showcase), and its evolution chapters.
    tour: Option<u64>,
    chapters: Vec<usize>,
}

fn dump(cli: &Cli, plan: Plan, with: &[&Preset], out: Out<'_>) -> Result<()> {
    let Plan {
        playlist,
        interval,
        tour,
        chapters,
    } = plan;
    let recording = matches!(out, Out::Record(_));
    let scale = cli.scale.clamp(0.25, 8.0);
    let desk = desk(cli);
    let px = |v: f64| (v * scale).round() as i64;
    let b = desk.bounds;
    let (width, height) = (px(b.w).max(1) as u32, px(b.h).max(1) as u32);
    // The default settings with the command line's changes (not the saved
    // file: a dump is reproducible).
    let settings = cli.settings(Settings::default());
    let fps = cli.fps.unwrap_or(30);
    let frames = (cli.seconds * f64::from(fps)).round().max(1.0) as u32;
    tracing::info!(
        presets = playlist.len(),
        first = playlist[0].name,
        canvas = ?desk.canvas,
        entities = desk.entities,
        screens = desk.screens.len(),
        frames,
        steps = cli.tool_steps(),
        "dump"
    );

    let gpu = Gpu::headless()?;
    let mut outputs: Vec<(Display, Offscreen, [usize; 2])> = desk
        .screens
        .iter()
        .map(|r| {
            let size = [px(r.w).max(1) as u32, px(r.h).max(1) as u32];
            let mut display = Display::new(&gpu.device, &gpu.queue, size, DUMP_FORMAT);
            display.mode = view_mode(cli);
            let at = [px(r.x - b.x) as usize, px(r.y - b.y) as usize];
            (display, Offscreen::new(&gpu, size), at)
        })
        .collect();
    let mut show = Show::new(ShowOptions {
        presets: playlist,
        preset: 0,
        interval,
        fade: secs(cli.fade).unwrap_or_default(),
        // A recording's palettes follow its seed (a take can be made again).
        palette: settings.palette_kind().map(|kind| {
            let seed = cli
                .palette_seed
                .unwrap_or_else(|| if recording { cli.seed } else { clock_seed() });
            (kind, seed)
        }),
        framing: framing_mood(&settings),
        with: with.iter().map(|p| (*p).clone()).collect(),
        title: settings
            .subtitles
            .then(|| (NAME.to_owned(), env!("CARGO_PKG_VERSION").to_owned())),
        look: fluoddity_core::display::Look {
            membranes: settings.look == fluoddity_core::settings::LookChoice::Membranes,
            ..cli.look()
        },
        steps: cli.tool_steps(),
        layout: cli.layout.into(),
        fps,
        texel: cli.tool_texel(),
        headless: true,
        tour,
        chapters,
        // `--evolve`: lineages by cohort, from the preset's cohorts or
        // `--lineages` strong mutants.
        cell_types: cell_types(cli),
        hue_tilt: cli.hue_tilt,
        merge_colours: cli.merge_colours,
        transition: cli.transition.transition(),
        hour: cli.hour,
        evolve: cli.evolve.then_some(fluoddity_gpu::show::Evolve {
            lineages: cli.lineages,
            generation_seconds: cli.generation,
            gap: cli
                .gap
                .unwrap_or(fluoddity_core::evolution::Policy::default().gap),
            patience: cli
                .patience
                .unwrap_or(fluoddity_core::evolution::Policy::default().patience),
            seed: cli.seed,
        }),
    });
    // The main screen is the one at the desktop's origin, as on a real
    // desk (large bodies are centred on it, captions show there).
    let reference = desk
        .screens
        .iter()
        .position(|r| r.x == 0.0 && r.y == 0.0)
        .unwrap_or(0);
    show.build(&gpu, desk, reference);

    let stem = match out {
        Out::Png(path) => path.with_extension(""),
        Out::Record(_) => std::path::PathBuf::new(),
    };
    // The desk's picture, every screen in its place (RGBA).
    let mut picture = vec![0u8; width as usize * height as usize * 4];
    let composite = |outputs: &[(Display, Offscreen, [usize; 2])], picture: &mut [u8]| {
        for (display, target, at) in outputs {
            let rgba = target.read(&gpu)?;
            for (y, row) in rgba
                .chunks_exact(display.size()[0] as usize * 4)
                .enumerate()
            {
                let start = ((at[1] + y) * width as usize + at[0]) * 4;
                let end = (start + row.len()).min(picture.len());
                picture[start..end].copy_from_slice(&row[..end - start]);
            }
        }
        anyhow::Ok(())
    };
    let mut sink: Option<Box<dyn std::io::Write>> = match out {
        Out::Record(path) if path.as_os_str() == "-" => {
            Some(Box::new(std::io::BufWriter::new(std::io::stdout().lock())))
        }
        Out::Record(path) => Some(Box::new(std::io::BufWriter::new(
            std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?,
        ))),
        Out::Png(_) => None,
    };
    let fade_frames = (cli.fade_out.max(0.0) * f64::from(fps)).round() as u32;
    let mut bgra = Vec::new();

    let started = Instant::now();
    for n in 0..frames {
        let mut list: Vec<Output<'_>> = outputs
            .iter_mut()
            .enumerate()
            .map(|(index, (display, target, _))| Output {
                display,
                target: target.view(),
                index,
            })
            .collect();
        let birth = show.frame(&gpu, &mut list, reference, 1.0 / f64::from(fps));
        drop(list);
        wait(&gpu)?;
        if let Some(sink) = &mut sink {
            composite(&outputs, &mut picture)?;
            // The last `--fade-out` seconds fade to black.
            let left = frames - n;
            let gain = if left <= fade_frames {
                f32::from(u16::try_from(left - 1).unwrap_or(u16::MAX)) / fade_frames as f32
            } else {
                1.0
            };
            bgra.clear();
            bgra.extend(picture.as_chunks::<4>().0.iter().flat_map(|p| {
                let f = |v: u8| (f32::from(v) * gain).round() as u8;
                [f(p[2]), f(p[1]), f(p[0]), 255]
            }));
            sink.write_all(&bgra).context("writing a frame")?;
            continue;
        }
        if let Some(birth) = birth {
            // The world as it was at the birth, from the first screen.
            let (display, target, _) = &outputs[0];
            let rgba = target.read(&gpu)?;
            let [w, h] = display.size();
            let at = format!("{}-g{:03}.png", stem.display(), birth.generation);
            image::save_buffer(&at, &rgba, w, h, image::ExtendedColorType::Rgba8)
                .with_context(|| format!("writing {at}"))?;
        }
    }
    let ms = started.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);
    let path = match out {
        Out::Record(path) => {
            if let Some(mut sink) = sink {
                sink.flush().context("writing the last frames")?;
            }
            tracing::info!(
                path = %path.display(),
                width,
                height,
                fps,
                frames,
                ms_per_frame = format_args!("{ms:.2}"),
                "wrote recording"
            );
            return Ok(());
        }
        Out::Png(path) => path,
    };
    composite(&outputs, &mut picture)?;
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

/// `--bench`: `--rounds` rounds of `frames` frames of one screen of
/// `--size` (at `--scale`) offscreen, back to back after a warm-up, each
/// timed on the wall clock once the GPU has finished them all; logs every
/// round, then the minimum and the median (a real change moves both).
///
/// Whole frames, not per-pass timestamps: on Apple GPUs passes overlap and
/// each one's time takes in the others'. Stage costs come from differences
/// (more steps, more blur samples).
fn bench(cli: &Cli, preset: &Preset, frames: u32) -> Result<()> {
    let desk = desk(cli);
    let r = desk.screens[0];
    let scale = cli.scale.clamp(0.25, 8.0);
    let size = [
        (r.w * scale).round().max(1.0) as u32,
        (r.h * scale).round().max(1.0) as u32,
    ];
    let look = cli.look();
    match load_average() {
        Some(load) if load > 4.0 => {
            tracing::warn!(load, "the machine is busy: these numbers are noise")
        }
        Some(load) => tracing::info!(load, "load average (1 min)"),
        None => {}
    }
    let gpu = Gpu::headless()?;
    let mut simulation = Simulation::new(
        &gpu.device,
        &gpu.queue,
        &preset.saved.configs[0],
        preset.saved.world,
        desk.canvas,
        desk.entities,
    );
    simulation.set_layout(cli.layout.into());
    let mut display = Display::new(&gpu.device, &gpu.queue, size, DUMP_FORMAT);
    display.mode = view_mode(cli);
    display.palette =
        tool_palette(cli).map(|(kind, seed)| Palette::draw(kind, seed, cli.hour.unwrap_or(12.0)));
    display.merge_colours = cli.merge_colours;
    let target = Offscreen::new(&gpu, size);
    let view = desk.view(0, size);
    // At most `IN_FLIGHT` frames queued, as a swap chain allows: with no
    // limit every frame's buffers stay alive until the end (4 GB at 600
    // frames on the M1 Pro), which no real run does.
    const IN_FLIGHT: usize = 2;
    let mut submitted = std::collections::VecDeque::with_capacity(IN_FLIGHT + 1);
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
                cli.tool_steps(),
            );
            fluoddity_gpu::timing::resolve(&mut encoder);
            submitted.push_back(gpu.queue.submit([encoder.finish()]));
            fluoddity_gpu::timing::collect(&gpu.device);
            if submitted.len() > IN_FLIGHT
                && let Some(oldest) = submitted.pop_front()
            {
                gpu.device
                    .poll(wgpu::PollType::Wait {
                        submission_index: Some(oldest),
                        timeout: None,
                    })
                    .map_err(|e| anyhow!("waiting for the GPU: {e}"))?;
            }
        }
        submitted.clear();
        wait(&gpu)
    };
    // Warm up (pipelines, the GPU's clocks), and let the world fill in.
    run(60)?;
    let mut rounds: Vec<f64> = (0..cli.rounds.max(1))
        .map(|round| {
            let started = Instant::now();
            run(frames)?;
            let ms = started.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);
            tracing::info!(round, ms_per_frame = format_args!("{ms:.3}"), "bench round");
            Ok(ms)
        })
        .collect::<Result<_>>()?;
    rounds.sort_by(f64::total_cmp);
    let (min, median) = (rounds[0], rounds[rounds.len() / 2]);
    tracing::info!(
        preset = preset.name,
        width = size[0],
        height = size[1],
        canvas = ?desk.canvas,
        entities = desk.entities,
        steps = cli.tool_steps(),
        blur = look.motion_blur_samples,
        bloom = look.bloom,
        frames,
        rounds = rounds.len(),
        min_ms = format_args!("{min:.3}"),
        median_ms = format_args!("{median:.3}"),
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
    let mut presets = fluoddity_core::preset::shipped();
    if let Some(dir) = &cli.preset_dir {
        let found = fluoddity_core::preset::read_dir(dir)?;
        tracing::info!(dir = %dir.display(), presets = found.len(), "read presets");
        presets.extend(found);
    }
    if cli.list {
        for p in &presets {
            tracing::info!(category = %p.category, name = %p.name, notes = %p.saved.notes, "preset");
        }
        return Ok(());
    }
    let wanted = cli.preset.as_deref().unwrap_or("Orchids");
    let index = presets
        .iter()
        .position(|p| p.name.eq_ignore_ascii_case(wanted))
        .with_context(|| format!("no preset {wanted:?} (see --list)"))?;
    let with: Vec<&Preset> = cli
        .with
        .iter()
        .flatten()
        .map(|n| {
            presets
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(n))
                .with_context(|| format!("no preset {n:?} (see --list)"))
        })
        .collect::<Result<_>>()?;
    match mode {
        Mode::Configure { parent } => {
            #[cfg(windows)]
            {
                let saved = configure::run(parent)?;
                tracing::info!(saved, "settings dialog closed");
            }
            #[cfg(not(windows))]
            {
                // The macOS bundle has its Options sheet; here the file is
                // shown, to edit by hand (or with --save).
                let _ = parent;
                let path = Settings::path().context("no settings directory on this system")?;
                tracing::info!(path = %path.display(), "settings file");
                let settings = Settings::load();
                for line in settings.to_toml().context("encoding settings")?.lines() {
                    tracing::info!("{line}");
                }
            }
            Ok(())
        }
        Mode::Dump { path } => {
            // `--only`: those in turn on the interval (a page turn to look
            // at); else the one preset.
            let playlist: Vec<Preset> = match &cli.only {
                Some(names) => names
                    .iter()
                    .map(|n| {
                        presets
                            .iter()
                            .find(|p| p.name.eq_ignore_ascii_case(n))
                            .cloned()
                            .with_context(|| format!("no preset {n:?} (see --list)"))
                    })
                    .collect::<Result<_>>()?,
                None => vec![presets[index].clone()],
            };
            let interval = cli.interval.and_then(secs).filter(|_| playlist.len() > 1);
            let plan = Plan {
                playlist,
                interval,
                tour: None,
                chapters: Vec::new(),
            };
            dump(&cli, plan, &with, Out::Png(&path))
        }
        Mode::Record { path } => {
            // `--only` or `--preset` as in a dump; else the settings'
            // `play` (`--play`), in the order drawn from `--seed`.
            let settings = cli.settings(Settings::default());
            let plan = match (&cli.only, &cli.preset) {
                (Some(names), _) => Plan {
                    playlist: names
                        .iter()
                        .map(|n| {
                            presets
                                .iter()
                                .find(|p| p.name.eq_ignore_ascii_case(n))
                                .cloned()
                                .with_context(|| format!("no preset {n:?} (see --list)"))
                        })
                        .collect::<Result<_>>()?,
                    interval: cli.interval.and_then(secs),
                    tour: None,
                    chapters: Vec::new(),
                },
                (None, Some(_)) => Plan {
                    playlist: vec![presets[index].clone()],
                    interval: None,
                    tour: None,
                    chapters: Vec::new(),
                },
                (None, None) => {
                    let play = Play::parse(&settings.play, &presets);
                    let list = play.playlist(&presets, cli.seed);
                    tracing::info!(play = play.name(), presets = list.presets.len(), "playlist");
                    Plan {
                        playlist: list.presets,
                        interval: match play {
                            Play::One(_) => None,
                            _ => Some(std::time::Duration::from_secs(
                                u64::from(settings.interval) * 60,
                            )),
                        },
                        tour: (play == Play::Showcase).then_some(cli.seed),
                        chapters: list.chapters,
                    }
                }
            };
            dump(&cli, plan, &with, Out::Record(&path))
        }
        Mode::Bench(frames) => bench(&cli, &presets[index], frames),
        Mode::Survey { dir } => {
            let chosen: Vec<&Preset> = match &cli.only {
                Some(names) => names
                    .iter()
                    .map(|n| {
                        presets
                            .iter()
                            .find(|p| p.name.eq_ignore_ascii_case(n))
                            .with_context(|| format!("no preset {n:?} (see --list)"))
                    })
                    .collect::<Result<_>>()?,
                None => presets.iter().collect(),
            };
            let desk = desk(&cli);
            survey::run(&chosen, &survey_options(&cli, &desk, &with, false), &dir)
        }
        Mode::Search { dir } => search(&cli, &presets, &dir),
        mode => {
            // The saved settings with the command line's changes.
            let settings = cli.settings(Settings::load());
            if cli.save {
                settings.save()?;
                return Ok(());
            }
            // What plays: `--only` (these, in this order, from the first or
            // `--preset` when it is one of them), else `--preset` (that one,
            // without end), else the settings' `play` (a collection,
            // shuffled, or one preset).
            let interval = secs(cli.interval.unwrap_or(f64::from(settings.interval) * 60.0));
            // `--evolve`, or `play = "evolution"` (when no `--review`,
            // `--only` or `--preset` chooses the worlds): every world evolves.
            let evolving = cli.evolve
                || (cli.review.is_none()
                    && cli.only.is_none()
                    && cli.preset.is_none()
                    && Play::parse(&settings.play, &presets) == Play::Evolution);
            let review = match (&cli.review, &cli.preset_dir) {
                (Some(file), Some(dir)) => Some((file.clone(), review_list(file, dir)?)),
                (Some(_), None) => anyhow::bail!("--review needs --preset-dir"),
                _ => None,
            };
            let (presets, index, interval, tour, chapters) = match (&cli.only, &cli.preset) {
                _ if review.is_some() => {
                    let list = review.as_ref().map(|(_, l)| l.clone()).unwrap_or_default();
                    if list.is_empty() {
                        tracing::info!("nothing left to review");
                        return Ok(());
                    }
                    tracing::info!(presets = list.len(), "review");
                    (list, 0, None, None, Vec::new())
                }
                (Some(names), _) => {
                    let chosen = names
                        .iter()
                        .map(|n| {
                            presets
                                .iter()
                                .find(|p| p.name.eq_ignore_ascii_case(n))
                                .cloned()
                                .with_context(|| format!("no preset {n:?} (see --list)"))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let at = chosen
                        .iter()
                        .position(|p| p.name.eq_ignore_ascii_case(wanted))
                        .unwrap_or(0);
                    (chosen, at, interval, None, Vec::new())
                }
                (None, Some(_)) => (vec![presets[index].clone()], 0, None, None, Vec::new()),
                (None, None) => {
                    let play = Play::parse(&settings.play, &presets);
                    if let Play::One(_) = play {
                        let playlist = play
                            .order(&presets, 0)
                            .iter()
                            .map(|&i| presets[i].clone())
                            .collect();
                        (playlist, 0, None, None, Vec::new())
                    } else {
                        let seed = clock_seed();
                        let list = play.playlist(&presets, seed);
                        tracing::info!(
                            play = play.name(),
                            presets = list.presets.len(),
                            "playlist"
                        );
                        let playlist = list.presets;
                        // The showcase: a quick tour, not the interval.
                        let tour = (play == Play::Showcase).then_some(seed);
                        // ...with its evolution chapters.
                        let chapters = list.chapters;
                        (playlist, 0, interval, tour, chapters)
                    }
                }
            };
            app::run(app::Options {
                mode,
                show: ShowOptions {
                    presets,
                    preset: index,
                    interval,
                    fade: secs(cli.fade).unwrap_or_default(),
                    palette: palette_choice(&settings, &cli),
                    framing: framing_mood(&settings),
                    with: with.iter().map(|p| (*p).clone()).collect(),
                    title: settings
                        .subtitles
                        .then(|| (NAME.to_owned(), env!("CARGO_PKG_VERSION").to_owned())),
                    look: fluoddity_core::display::Look {
                        membranes: settings.look == fluoddity_core::settings::LookChoice::Membranes,
                        ..cli.look()
                    },
                    steps: cli
                        .steps
                        .unwrap_or_else(|| settings.steps_per_frame(settings.fps)),
                    layout: cli.layout.into(),
                    fps: settings.fps,
                    texel: cli.texel.unwrap_or_else(|| settings.points_per_texel()),
                    headless: false,
                    tour,
                    chapters,
                    cell_types: cell_types(&cli),
                    hue_tilt: cli.hue_tilt,
                    merge_colours: cli.merge_colours,
                    transition: cli.transition.transition(),
                    hour: cli.hour,
                    evolve: evolving.then_some(fluoddity_gpu::show::Evolve {
                        lineages: None,
                        generation_seconds: fluoddity_gpu::show::GENERATION_SECONDS,
                        gap: fluoddity_core::evolution::Policy::default().gap,
                        patience: fluoddity_core::evolution::Policy::default().patience,
                        seed: clock_seed(),
                    }),
                },
                view: view_mode(&cli),
                exit_after: cli.exit_after(),
                size: cli.size,
                monitors: settings.monitors.clone(),
                review: review.map(|(file, _)| file),
            })
        }
    }
}

/// `--review`: DIR's presets in file-name order, less those FILE already
/// judges (its lines are "NAME VERDICT").
fn review_list(file: &std::path::Path, dir: &std::path::Path) -> Result<Vec<Preset>> {
    let judged: std::collections::HashSet<String> = std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_whitespace().next().map(str::to_owned))
        .collect();
    let mut list = fluoddity_core::preset::read_dir(dir)?;
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list.retain(|p| !judged.contains(&p.name));
    Ok(list)
}
