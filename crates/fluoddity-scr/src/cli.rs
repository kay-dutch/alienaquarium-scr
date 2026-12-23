//! Command line, including the Windows screensaver conventions.
//! Adapted from matrixdreams-scr / drivey-scr / NoSignal (MIT; portions
//! copyright (c) 2026 kay-dutch).

use fluoddity_core::settings::{FramingChoice, LookChoice, PaletteChoice, Settings};
use std::path::PathBuf;
use std::time::Duration;

use clap::{Parser, ValueEnum};
use fluoddity_core::display::Look;

/// What the views draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ViewArg {
    /// One sprite per particle (upstream's default).
    Particles,
    /// The trail field, coloured by direction.
    Trail,
}

/// How the cohorts of grid-start presets are placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum LayoutArg {
    /// A honeycomb filled ring by ring from the centre (a kaleidoscope).
    Hex,
    /// Upstream's grid, in rows.
    Grid,
}

impl From<LayoutArg> for fluoddity_core::layout::Layout {
    fn from(l: LayoutArg) -> Self {
        match l {
            LayoutArg::Hex => fluoddity_core::layout::Layout::Hex,
            LayoutArg::Grid => fluoddity_core::layout::Layout::Grid,
        }
    }
}

/// The colours particles are drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PaletteArg {
    /// Upstream's: the full colour wheel, in order.
    Rainbow,
    /// Random shades in a random order, drawn per world.
    Random,
    /// Related shades of one random hue, drawn per world.
    LessRandom,
    /// Less random shades following the time of day (`--hour` to fix it).
    TimeOfDay,
    /// An animal's colouring (tiger, coral snake, nudibranch...), drawn
    /// per world.
    Animal,
}

/// How one world gives way to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TransitionArg {
    /// Drops fall on the old world and their rings wash it away.
    Rings,
    /// The old world fades to black and its page turns.
    Page,
}

impl TransitionArg {
    /// The show's.
    pub fn transition(self) -> fluoddity_gpu::show::Transition {
        match self {
            TransitionArg::Rings => fluoddity_gpu::show::Transition::Rings,
            TransitionArg::Page => fluoddity_gpu::show::Transition::Page,
        }
    }
}

/// The look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum LookArg {
    /// Upstream's glow.
    Glow,
    /// Bodies' edges lit as skins, insides dimmed.
    Membranes,
}

/// Where the framing puts the bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum FramingArg {
    /// On the thirds, preferring the rising diagonal (bright).
    Rising,
    /// On the thirds, preferring the falling diagonal (sombre).
    Falling,
    /// On any of the thirds.
    Thirds,
    /// Not moved.
    Off,
}

/// How the program was asked to run.
#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    /// Full screen on every monitor, exit on any input.
    Saver,
    /// `n` small windows, one simulated monitor each, for development.
    Test(usize),
    /// One resizable window.
    Window,
    /// Render `--seconds` headless and save the last frame as a PNG.
    Dump {
        /// Output file.
        path: PathBuf,
    },
    /// Render `--seconds` headless, every frame as raw BGRA (a video).
    Record {
        /// Output file, `-` for standard output.
        path: PathBuf,
    },
    /// Render frames offscreen as fast as the GPU allows and report the
    /// time per frame.
    Bench(u32),
    /// Run presets headless and measure them (frames, bodies) at chosen
    /// moments.
    Survey {
        /// Output folder (frames and `survey.csv`).
        dir: PathBuf,
    },
    /// Generate new presets and survey them.
    Search {
        /// Output folder (`presets/`, frames and `survey.csv`).
        dir: PathBuf,
    },
    /// Windows screensaver preview inside the control panel's window.
    Preview(isize),
    /// The settings: a dialog on Windows; elsewhere the file's path and
    /// contents in the log.
    Configure {
        /// The window handle from `/c:hwnd`.
        parent: Option<isize>,
    },
}

/// Fluoddity, aphid91's particle simulation, as a screensaver.
#[derive(Debug, Parser)]
#[command(name = "fluoddity-scr", version, about, long_about = None)]
pub struct Cli {
    /// Run as the screensaver: full screen on every monitor, exit on any
    /// input (also the default).
    #[arg(short = 's', long)]
    pub saver: bool,

    /// N windows, as N monitors side by side, three to a row.
    #[arg(short = 't', long, value_name = "N")]
    pub test: Option<usize>,

    /// One resizable window.
    #[arg(short = 'w', long)]
    pub window: bool,

    /// Render `--seconds` headless and save the last frame as a PNG.
    #[arg(long, value_name = "FILE")]
    pub dump: Option<PathBuf>,

    /// Render `--seconds` headless and write every frame as raw BGRA to
    /// FILE (`-`: standard output), for `scripts/bgra2mp4.swift` (a video).
    /// Plays `--play` (the settings' default otherwise) in the order drawn
    /// from `--seed`, the showcase with its evolution chapters, unless
    /// `--only` or `--preset` choose.
    #[arg(long, value_name = "FILE")]
    pub record: Option<PathBuf>,

    /// With --record: fade the last SECS to black.
    #[arg(long, default_value_t = 0.0, value_name = "SECS")]
    pub fade_out: f64,

    /// Render `--rounds` rounds of FRAMES frames of `--size` offscreen,
    /// after a warm-up, and log the time per frame (minimum and median).
    #[arg(long, value_name = "FRAMES")]
    pub bench: Option<u32>,

    /// With --bench: how many timed rounds (the minimum and median are
    /// reported).
    #[arg(long, default_value_t = 5, value_name = "N")]
    pub rounds: u32,

    /// Run every preset (or `--only`) headless; at each `--at` moment save
    /// the frame and measure it (frame verdict, bodies) into
    /// DIR/survey.csv.
    #[arg(long, value_name = "DIR")]
    pub survey: Option<PathBuf>,

    /// Generate `--candidates` new presets (fresh rules and mutants of
    /// `--from`), write them to DIR/presets/ and survey them into DIR.
    #[arg(long, value_name = "DIR")]
    pub search: Option<PathBuf>,

    /// With --search: how many candidates.
    #[arg(long, default_value_t = 100, value_name = "N")]
    pub candidates: u32,

    /// With --search: the random seed (a search is reproducible from it);
    /// with --record: the playlist's order, its tour slots and, unless
    /// `--palette-seed` is given, its palettes.
    #[arg(long, default_value_t = 1)]
    pub seed: u64,

    /// With --search: the parents (names); by default the owner's
    /// favourites so far.
    #[arg(long, value_delimiter = ',', value_name = "NAME,...")]
    pub from: Option<Vec<String>>,

    /// With --search: candidates are ecosystems, two of the `--from`
    /// presets in one world (the first's), instead of new rules.
    #[arg(long)]
    pub pairs: bool,

    /// With --search: the share of fresh rules (the rest are mutants).
    #[arg(long, default_value_t = 0.5, value_name = "0-1")]
    pub fresh: f64,

    /// With --search: the mutants are gentle variants (the rule alone
    /// changed a little: the showcase's pairs, metamorphosis).
    #[arg(long)]
    pub variants: bool,

    /// With --search --variants: how far the rule is mutated (default the
    /// showcase's 0.06; the NegativeSpace family searches about 0.1).
    #[arg(long, value_name = "AMOUNT")]
    pub amount: Option<f64>,

    /// With --window and --preset-dir: judge DIR's presets one by one,
    /// each played without end: Space appends "NAME ok" to FILE, Esc "NAME
    /// drop", and either goes on to the next (q quits; presets already in
    /// FILE are skipped, so a review resumes).
    #[arg(long, value_name = "FILE")]
    pub review: Option<PathBuf>,

    /// Also read the presets in DIR (*.json, as written by --search).
    #[arg(long, value_name = "DIR")]
    pub preset_dir: Option<PathBuf>,

    /// With --survey and --search: the moments, in seconds of displayed
    /// frames.
    #[arg(
        long,
        value_delimiter = ',',
        default_value = "10,60,180",
        value_name = "SECS,..."
    )]
    pub at: Vec<f64>,

    /// The hue tilt: colours drift this many turns either way across the
    /// desk, so bands of one colour lie along the rising diagonal (0: off).
    #[arg(long, default_value_t = fluoddity_gpu::show::HUE_TILT, value_name = "TURNS")]
    pub hue_tilt: f32,

    /// The hour (local, 0-24) the time-of-day palettes follow, instead of
    /// the clock's (for renders).
    #[arg(long, value_name = "0-24")]
    pub hour: Option<f64>,

    /// The colour merge: a body whose particles' hues spread round the
    /// wheel moves toward their mean, so it shows a colour rather than the
    /// grey their light adds up to; the strength, 0 (off) to 1.
    #[arg(long, default_value_t = fluoddity_gpu::show::MERGE_COLOURS, value_name = "0-1")]
    pub merge_colours: f32,

    /// How one world gives way to the next.
    #[arg(long, value_enum, default_value_t = TransitionArg::Rings)]
    pub transition: TransitionArg,

    /// No captions (the name at the start, each world's as it begins).
    #[arg(long)]
    pub no_subtitles: bool,

    /// Cell types per cohort (1 = off, 2 = multicellular: particles on a
    /// ridge of their body switch to a related rule). With --search:
    /// candidates are the `--from` presets with fresh cell types.
    #[arg(long, default_value_t = 1, value_name = "N")]
    pub cell_types: u32,

    /// Evolve the worlds (lineages by cohort): a generation every
    /// --generation seconds (the window modes: 20); with --dump a frame is
    /// saved at each birth.
    #[arg(long)]
    pub evolve: bool,

    /// With --evolve: start from this many lineages with fresh random
    /// rules (the preset's physics) instead of the preset's own cohorts.
    #[arg(long, value_name = "N")]
    pub lineages: Option<usize>,

    /// With --evolve: seconds per generation.
    #[arg(long, default_value_t = 20.0, value_name = "SECS")]
    pub generation: f64,

    /// With --evolve: how far the worst lineage must trail the best for a
    /// birth (the show's 0.25; the tour's evolution chapters use 0.08).
    #[arg(long, value_name = "SCORE")]
    pub gap: Option<f32>,

    /// With --evolve: scoring rounds without a birth before one is forced
    /// (the show's 2; 0 never).
    #[arg(long, value_name = "ROUNDS")]
    pub patience: Option<u32>,

    /// Other species to put in each preset's world (names, any case):
    /// they share it, the preset's world settings lead.
    #[arg(long, value_delimiter = ',', value_name = "NAME,...")]
    pub with: Option<Vec<String>>,

    /// Only these presets (names, any case): with --survey, the ones
    /// measured; in the window modes, the ones the keys step through.
    #[arg(long, value_delimiter = ',', value_name = "NAME,...")]
    pub only: Option<Vec<String>>,

    /// The settings: a dialog on Windows; elsewhere log the settings
    /// file's path and contents.
    #[arg(short = 'c', long)]
    pub configure: bool,

    /// List the shipped presets and exit.
    #[arg(long)]
    pub list: bool,

    /// One preset (a shipped file's name, any case), played without end.
    /// Without it the window modes play the showcase (`--dump` and
    /// `--bench` use Orchids).
    #[arg(long)]
    pub preset: Option<String>,

    /// Seconds each showcase preset plays (giants twice as long); default
    /// the settings' minutes.
    #[arg(long, value_name = "SECS")]
    pub interval: Option<f64>,

    /// What the window modes play: "best", "showcase" (a quick tour of
    /// all, the best first), "giants", "finds", "all" or a preset's name
    /// (default: the settings').
    #[arg(long, value_name = "NAME")]
    pub play: Option<String>,

    /// Save the settings, as the file has them with this command line's
    /// changes, and exit.
    #[arg(long)]
    pub save: bool,

    /// Seconds of fading through black between showcase presets.
    #[arg(long, default_value_t = 2.0, value_name = "SECS")]
    pub fade: f64,

    /// Window, dump or bench size in points, WIDTHxHEIGHT.
    #[arg(long, default_value = "1280x720", value_parser = parse_size)]
    pub size: (u32, u32),

    /// With --dump: a desktop of several screens instead of one, each
    /// WIDTHxHEIGHT+X+Y in points, comma separated.
    #[arg(long, value_delimiter = ',', value_parser = parse_screen)]
    pub screens: Option<Vec<(f64, f64, f64, f64)>>,

    /// With --dump and --bench: pixels per point, as on a Retina display (2).
    #[arg(long, default_value_t = 1.0, value_name = "SCALE")]
    pub scale: f64,

    /// Points per canvas texel: the simulation's resolution (the particle
    /// count follows, at upstream's density); default the settings' size
    /// (2, normal) in the window modes, 2 in the tools.
    #[arg(long, value_name = "POINTS")]
    pub texel: Option<f64>,

    /// With --dump: how long to run, in seconds of displayed frames.
    #[arg(long, default_value_t = 20.0, value_name = "SECS")]
    pub seconds: f64,

    /// Frames per second (default: the settings', 30 in the tools).
    #[arg(long, value_name = "FPS")]
    pub fps: Option<u32>,

    /// Physics sub-steps per frame; default the settings' speed at the
    /// frame rate (10 at 30 frames, normal) in the window modes, 10 in the
    /// tools.
    #[arg(long, value_name = "N")]
    pub steps: Option<u32>,

    /// Motion blur: renders averaged per frame (1 = none).
    #[arg(long, default_value_t = 1)]
    pub blur: u32,

    /// What to draw.
    #[arg(long, value_enum, default_value = "particles")]
    pub view: ViewArg,

    /// Linear exposure before the tone curve.
    #[arg(long, default_value_t = Look::default().brightness)]
    pub brightness: f32,

    /// No bloom.
    #[arg(long)]
    pub no_bloom: bool,

    /// The look: upstream's glow, or membranes (bodies' edges lit as
    /// skins, insides dimmed).
    #[arg(long, value_enum)]
    pub look: Option<LookArg>,

    /// Where grid-start presets place their cohorts.
    #[arg(long, value_enum, default_value = "hex")]
    pub layout: LayoutArg,

    /// The colours particles are drawn in (key c: another palette); default
    /// the settings' (random), the rainbow in --survey and --search.
    #[arg(long, value_enum)]
    pub palette: Option<PaletteArg>,

    /// Shift wrapping worlds, slowly, to put the biggest bodies on the
    /// screens' thirds (default: the settings', rising).
    #[arg(long, value_enum)]
    pub framing: Option<FramingArg>,

    /// The random palette's seed (otherwise from the clock; per world in the
    /// showcase).
    #[arg(long, value_name = "N")]
    pub palette_seed: Option<u64>,

    /// Quit after this many seconds (any windowed mode).
    #[arg(long, value_name = "SECS")]
    pub exit_after: Option<f64>,
}

/// `WIDTHxHEIGHT`.
fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("expected WIDTHxHEIGHT, got {s}"))?;
    let w: u32 = w.trim().parse().map_err(|e| format!("bad width: {e}"))?;
    let h: u32 = h.trim().parse().map_err(|e| format!("bad height: {e}"))?;
    if w == 0 || h == 0 {
        return Err("size must be positive".into());
    }
    if w > 16_384 || h > 16_384 {
        return Err("size must be at most 16384x16384".into());
    }
    Ok((w, h))
}

/// `WIDTHxHEIGHT+X+Y` (X and Y may be negative: `+-500`) as
/// `(x, y, width, height)`.
fn parse_screen(s: &str) -> Result<(f64, f64, f64, f64), String> {
    let mut parts = s.trim().split('+');
    let (w, h) = parse_size(parts.next().unwrap_or_default())?;
    let mut at = || -> Result<f64, String> {
        parts
            .next()
            .ok_or_else(|| format!("expected WIDTHxHEIGHT+X+Y, got {s}"))?
            .trim()
            .parse::<f64>()
            .map_err(|e| format!("bad position in {s}: {e}"))
    };
    let (x, y) = (at()?, at()?);
    Ok((x, y, f64::from(w), f64::from(h)))
}

/// Clamp a seconds value from the command line to something `Duration`
/// accepts: finite, at least 0, at most a day.
fn secs(v: f64) -> Option<Duration> {
    v.is_finite()
        .then(|| Duration::from_secs_f64(v.clamp(0.0, 86_400.0)))
}

/// Windows passes `/s`, `/c[:hwnd]` or `/p hwnd` (also `/p:hwnd`) to a
/// `.scr`. Returns the mode if the arguments follow that convention.
pub fn windows_saver_args(args: &[String]) -> Option<Mode> {
    let first = args.first()?;
    if !first.starts_with('/') || first.len() < 2 {
        return None;
    }
    let body = &first[1..];
    let (flag, inline) = match body.split_once(':') {
        Some((f, v)) => (f, Some(v)),
        None => (body, None),
    };
    let value = inline.map(str::to_string).or_else(|| args.get(1).cloned());
    let parse_hwnd = |v: Option<String>| {
        v.and_then(|v| v.trim().parse::<isize>().ok())
            .filter(|h| *h != 0)
    };
    match flag.to_ascii_lowercase().as_str() {
        "s" => Some(Mode::Saver),
        "p" | "l" => parse_hwnd(value).map(Mode::Preview),
        "c" | "a" => Some(Mode::Configure {
            parent: parse_hwnd(inline.map(str::to_string)),
        }),
        _ => None,
    }
}

impl Cli {
    /// Sub-steps a frame for the tools (dump, bench, survey, search):
    /// `--steps`, else 10 (the normal speed at 30 frames).
    pub fn tool_steps(&self) -> u32 {
        self.steps.unwrap_or(10).max(1)
    }

    /// Points per texel for the tools: `--texel`, else 2 (normal size).
    pub fn tool_texel(&self) -> f64 {
        self.texel.unwrap_or(2.0)
    }

    /// `saved` with what this command line changes.
    pub fn settings(&self, saved: Settings) -> Settings {
        let mut s = saved;
        if let Some(palette) = self.palette {
            s.palette = match palette {
                PaletteArg::Animal => PaletteChoice::Animal,
                PaletteArg::Random => PaletteChoice::Random,
                PaletteArg::LessRandom => PaletteChoice::LessRandom,
                PaletteArg::TimeOfDay => PaletteChoice::TimeOfDay,
                PaletteArg::Rainbow => PaletteChoice::Rainbow,
            };
        }
        if let Some(framing) = self.framing {
            s.framing = match framing {
                FramingArg::Rising => FramingChoice::Rising,
                FramingArg::Falling => FramingChoice::Falling,
                FramingArg::Thirds => FramingChoice::Thirds,
                FramingArg::Off => FramingChoice::Off,
            };
        }
        if let Some(look) = self.look {
            s.look = match look {
                LookArg::Glow => LookChoice::Glow,
                LookArg::Membranes => LookChoice::Membranes,
            };
        }
        if let Some(fps) = self.fps {
            s.fps = fps;
        }
        if let Some(secs) = self.interval {
            s.interval = (secs / 60.0).round().max(1.0) as u32;
        }
        if let Some(play) = &self.play {
            s.play = play.clone();
        }
        if self.no_subtitles {
            s.subtitles = false;
        }
        s.normalized()
    }

    /// The mode the arguments ask for.
    pub fn mode(&self) -> Mode {
        if self.configure {
            return Mode::Configure { parent: None };
        }
        if let Some(frames) = self.bench {
            return Mode::Bench(frames.max(1));
        }
        if let Some(dir) = &self.survey {
            return Mode::Survey { dir: dir.clone() };
        }
        if let Some(dir) = &self.search {
            return Mode::Search { dir: dir.clone() };
        }
        if let Some(path) = &self.record {
            return Mode::Record { path: path.clone() };
        }
        if let Some(path) = &self.dump {
            return Mode::Dump { path: path.clone() };
        }
        if let Some(n) = self.test {
            return Mode::Test(n.max(1));
        }
        if self.window {
            return Mode::Window;
        }
        Mode::Saver
    }

    /// How long to run, if limited.
    pub fn exit_after(&self) -> Option<Duration> {
        self.exit_after.and_then(secs)
    }

    /// The look from the options.
    pub fn look(&self) -> Look {
        Look {
            brightness: self.brightness,
            bloom: !self.no_bloom,
            motion_blur_samples: self.blur.max(1),
            membranes: self.look == Some(LookArg::Membranes),
            ..Look::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn windows_conventions() {
        assert_eq!(windows_saver_args(&args(&["/s"])), Some(Mode::Saver));
        assert_eq!(windows_saver_args(&args(&["/S"])), Some(Mode::Saver));
        assert_eq!(
            windows_saver_args(&args(&["/c"])),
            Some(Mode::Configure { parent: None })
        );
        assert_eq!(
            windows_saver_args(&args(&["/c:1234"])),
            Some(Mode::Configure { parent: Some(1234) })
        );
        assert_eq!(
            windows_saver_args(&args(&["/p", "4242"])),
            Some(Mode::Preview(4242))
        );
        assert_eq!(
            windows_saver_args(&args(&["/p:4242"])),
            Some(Mode::Preview(4242))
        );
        assert_eq!(windows_saver_args(&args(&["--test", "2"])), None);
        assert_eq!(windows_saver_args(&args(&["-s", "--steps", "1"])), None);
        assert_eq!(windows_saver_args(&args(&[])), None);
    }

    #[test]
    fn modes_and_sizes() {
        assert_eq!(Cli::parse_from(["fluoddity-scr"]).mode(), Mode::Saver);
        assert_eq!(
            Cli::parse_from(["fluoddity-scr", "--test", "0"]).mode(),
            Mode::Test(1)
        );
        let cli = Cli::parse_from(["fluoddity-scr", "--dump", "x.png", "--size", "320x240"]);
        assert_eq!(
            cli.mode(),
            Mode::Dump {
                path: "x.png".into()
            }
        );
        assert_eq!(cli.size, (320, 240));
        assert!(Cli::try_parse_from(["fluoddity-scr", "--size", "0x10"]).is_err());
        assert_eq!(
            parse_screen("1920x1080+-1920+-500"),
            Ok((-1920.0, -500.0, 1920.0, 1080.0))
        );
        let cli = Cli::parse_from(["fluoddity-scr", "--blur", "0", "--no-bloom"]);
        assert_eq!(cli.look().motion_blur_samples, 1);
        assert!(!cli.look().bloom);
    }
}
