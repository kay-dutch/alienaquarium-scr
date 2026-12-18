//! The windowed modes on winit 0.30: full screen on every monitor (the
//! saver), `--test N` small windows, one window, or the Windows preview.
//!
//! One GPU device and one simulation serve every window. The simulation's
//! world spans the desk (the bounding box of the screens, in logical
//! points); each window knows where its screen sits and shows that part of
//! the world (see `fluoddity_core::desk`). Every tick steps the simulation
//! once and draws every screen from it, in one command buffer.
//!
//! Adapted from matrixdreams-scr's `App`, itself from drivey-scr and
//! NoSignal (MIT; portions copyright (c) 2026 kay-dutch).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use fluoddity_core::config::Boundary;
use fluoddity_core::desk::{Desk, Rect};
use fluoddity_core::display::Look;
use fluoddity_core::framing::Mood;
use fluoddity_core::palette::{Kind, Palette};
use fluoddity_core::preset::Preset;
use fluoddity_gpu::display::Mode as ViewMode;
use fluoddity_gpu::frame::{Screen as FrameScreen, frame};
use fluoddity_gpu::{Display, Gpu, Simulation};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::monitor::MonitorHandle;
use winit::window::{Fullscreen, Window, WindowAttributes, WindowId, WindowLevel};

use crate::cli::Mode;
use crate::framing::Framing;
use crate::{clock_seed, power, present, priority};

/// What to run and how.
#[derive(Debug, Clone)]
pub struct Options {
    /// Saver, test windows, one window or the Windows preview.
    pub mode: Mode,
    /// The presets the keys step through, and the one to start with.
    pub presets: Vec<Preset>,
    /// Index of the first preset in `presets`.
    pub preset: usize,
    /// How frames are finished.
    pub look: Look,
    /// What the views draw.
    pub view: ViewMode,
    /// Physics sub-steps per frame.
    pub steps: u32,
    /// Where grid-start presets place their cohorts.
    pub layout: fluoddity_core::layout::Layout,
    /// Frames per second.
    pub fps: u32,
    /// Points per canvas texel.
    pub texel: f64,
    /// Quit after this long.
    pub exit_after: Option<Duration>,
    /// Size of the single window, in points.
    pub size: (u32, u32),
    /// How long each preset plays before the next (giants twice as long);
    /// none: the one preset plays without end.
    pub interval: Option<Duration>,
    /// Fading through black between presets.
    pub fade: Duration,
    /// Palettes of this kind from this seed, a fresh one per world (key c:
    /// the next, a: animal or random); none: upstream's rainbow (key w goes
    /// back to it).
    pub palette: Option<(Kind, u64)>,
    /// Shift wrapping worlds to put their bodies on the thirds, preferring
    /// this mood; none: no framing.
    pub framing: Option<Mood>,
    /// Other species in every preset's world.
    pub with: Vec<Preset>,
    /// Captions: the name at the start, each world's as it begins.
    pub subtitles: bool,
    /// Which monitors the saver covers, left to right (`settings::screens_on`).
    pub monitors: Vec<bool>,
}

/// Where a window's screen sits on the desk.
#[derive(Debug, Clone, Copy)]
enum Place {
    /// A real monitor: its rectangle in logical points.
    Monitor(Rect),
    /// A test window, tiled three to a row with no gaps, as monitors of
    /// one desktop would be: its corner on the desk, in physical pixels.
    Tile(u32, u32),
    /// The only screen.
    Alone,
}

/// One window with its surface and display.
struct Screen {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    display: Display,
    place: Place,
    /// Whether the last configure succeeded; an unconfigured surface is
    /// configured again before drawing, never drawn (wgpu panics).
    configured: bool,
    /// Whether the window system says the window cannot be seen.
    hidden: bool,
}

/// A graphics API refused a window's surface: try the next one.
#[derive(Debug)]
struct SurfaceRefused(wgpu::Backend);

impl std::fmt::Display for SurfaceRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the {:?} backend refused the window's surface", self.0)
    }
}

impl std::error::Error for SurfaceRefused {}

/// The winit application.
pub struct App {
    options: Options,
    instance: wgpu::Instance,
    gpu: Option<Gpu>,
    screens: Vec<Screen>,
    /// The world over the screens, and its simulation (built with the
    /// windows, again when the desk changes shape).
    desk: Option<Desk>,
    simulation: Option<Simulation>,
    /// Which of `options.presets` runs.
    preset: usize,
    started: Instant,
    /// When the preset playing started (its slot and its fade count from
    /// here).
    slot_started: Instant,
    /// The colours the worlds are drawn in (none: the rainbow), and how
    /// many palettes have been drawn.
    palette: Option<Palette>,
    palettes: u64,
    /// The world's framing (built with the world).
    framing: Option<Framing>,
    /// The captions (clock: `started`), and the one the first screen's
    /// display holds.
    captions: fluoddity_core::subtitles::Timeline,
    shown: Option<fluoddity_core::subtitles::Caption>,
    /// The window on the primary monitor: the captions show there.
    reference: usize,
    /// Shared with the pacing thread.
    pace: Arc<Pace>,
    frames: u64,
    cursor_origin: Option<(f64, f64)>,
    global_origin: Option<(f64, f64)>,
    /// The monitors the saver covers, as (x, y, width, height) in desktop
    /// pixels: the global mouse poll only counts movement on these.
    covered: Vec<(f64, f64, f64, f64)>,
    recoveries: u32,
    surface_errors: u64,
    excluded: wgpu::Backends,
    modifier_logged: bool,
    error: Option<anyhow::Error>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App")
            .field("options", &self.options.mode)
            .field("screens", &self.screens.len())
            .finish()
    }
}

/// Whether `key` is a modifier on its own (Alt, AltGr, Ctrl, Shift, the
/// Windows or Command key, Fn): those do not end the saver. Utilities that
/// hook a modifier report it as pressed with nobody at the keyboard.
fn is_modifier(key: &Key) -> bool {
    matches!(
        key,
        Key::Named(
            NamedKey::Alt
                | NamedKey::AltGraph
                | NamedKey::Control
                | NamedKey::Shift
                | NamedKey::Super
                | NamedKey::Meta
                | NamedKey::Hyper
                | NamedKey::Fn
                | NamedKey::FnLock
                | NamedKey::Symbol
        )
    )
}

/// How far the pointer must move to end the saver, in logical pixels.
const MOVE_THRESHOLD: f64 = 30.0;

/// Whether the pointer has moved more than `threshold` physical pixels.
fn moved_far(origin: (f64, f64), pos: (f64, f64), threshold: f64) -> bool {
    let (dx, dy) = (pos.0 - origin.0, pos.1 - origin.1);
    dx * dx + dy * dy > threshold * threshold
}

/// Input in the first moments after the windows appear is the host's,
/// not the user's.
const INPUT_GRACE: Duration = Duration::from_millis(1000);

/// Size of a `--test` window in physical pixels when the screen's size is
/// unknown.
const TILE: (u32, u32) = (480, 300);

/// Room around the `--test` windows in physical pixels: the left and top
/// margins, and the gaps between windows across and down (their title
/// bars).
const TILE_MARGIN: (u32, u32) = (40, 60);
const TILE_GAP: (u32, u32) = (20, 60);

/// Size of each of `n` `--test` windows in physical pixels: 16:10, as
/// large as three to a row fit on a screen of `screen` physical pixels.
fn tile_size(screen: Option<PhysicalSize<u32>>, n: usize) -> (u32, u32) {
    let Some(screen) = screen else {
        return TILE;
    };
    let cols = n.clamp(1, 3) as u32;
    let rows = n.div_ceil(3).max(1) as u32;
    let w = screen
        .width
        .saturating_sub(2 * TILE_MARGIN.0 + (cols - 1) * TILE_GAP.0)
        / cols;
    let h = screen
        .height
        .saturating_sub(2 * TILE_MARGIN.1 + (rows - 1) * TILE_GAP.1)
        / rows;
    let (w, h) = (w.min(h * 16 / 10), h.min(w * 10 / 16));
    if w < TILE.0 { TILE } else { (w, h) }
}

impl App {
    fn exits_on_input(&self) -> bool {
        self.options.mode == Mode::Saver
    }

    fn index_of(&self, id: WindowId) -> Option<usize> {
        self.screens.iter().position(|s| s.window.id() == id)
    }

    /// Screen `i`'s rectangle on the desk, in logical points.
    fn rect(&self, i: usize) -> Rect {
        let screen = &self.screens[i];
        let scale = screen.window.scale_factor();
        let (w, h) = (
            f64::from(screen.config.width) / scale,
            f64::from(screen.config.height) / scale,
        );
        match screen.place {
            Place::Monitor(rect) => Rect::new(rect.x, rect.y, w, h),
            Place::Tile(x, y) => Rect::new(f64::from(x) / scale, f64::from(y) / scale, w, h),
            Place::Alone => Rect::new(0.0, 0.0, w, h),
        }
    }

    /// The preset running.
    /// The species of `preset`'s world: it, and the `--with` ones.
    fn species(&self, preset: &Preset) -> Vec<(fluoddity_core::config::SimulationConfig, usize)> {
        let with: Vec<&Preset> = self.options.with.iter().collect();
        fluoddity_core::ecosystem::species(preset, &with)
    }

    fn current(&self) -> &Preset {
        &self.options.presets[self.preset]
    }

    /// Window attributes and places for the mode.
    /// Window attributes and places for the mode, and the index of the
    /// window on the primary monitor.
    fn window_plan(&self, event_loop: &ActiveEventLoop) -> (Vec<(WindowAttributes, Place)>, usize) {
        match &self.options.mode {
            Mode::Saver => {
                let mut monitors: Vec<MonitorHandle> = event_loop.available_monitors().collect();
                monitors.sort_by_key(|m| (m.position().x, m.position().y));
                if monitors.is_empty() {
                    monitors.extend(event_loop.primary_monitor());
                }
                let primary = event_loop.primary_monitor().map(|p| p.position());
                let on =
                    fluoddity_core::settings::screens_on(&self.options.monitors, monitors.len());
                let mut reference = 0;
                let plan: Vec<_> = monitors
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| on[*i])
                    .enumerate()
                    .map(|(k, (_, m))| {
                        if Some(m.position()) == primary {
                            reference = k;
                        }
                        let scale = m.scale_factor();
                        let rect = Rect::new(
                            f64::from(m.position().x) / scale,
                            f64::from(m.position().y) / scale,
                            f64::from(m.size().width) / scale,
                            f64::from(m.size().height) / scale,
                        );
                        let attrs = Window::default_attributes()
                            .with_title(crate::NAME)
                            .with_decorations(false)
                            .with_visible(false)
                            .with_position(m.position())
                            .with_inner_size(m.size())
                            .with_window_level(WindowLevel::AlwaysOnTop);
                        // On macOS the window goes into "simple" fullscreen
                        // after creation instead (no Spaces animation).
                        let attrs = if cfg!(target_os = "macos") {
                            attrs
                        } else {
                            attrs.with_fullscreen(Some(Fullscreen::Borderless(Some(m.clone()))))
                        };
                        (attrs, Place::Monitor(rect))
                    })
                    .collect();
                tracing::info!(screens = plan.len(), reference, "screens");
                (plan, reference)
            }
            Mode::Test(n) => {
                let (w, h) = tile_size(event_loop.primary_monitor().map(|m| m.size()), *n);
                let plan = (0..*n)
                    .map(|i| {
                        let attrs = Window::default_attributes()
                            .with_visible(false)
                            .with_title(format!("{} monitor {}", crate::NAME, i + 1))
                            .with_resizable(false)
                            .with_inner_size(PhysicalSize::new(w, h))
                            .with_position(PhysicalPosition::new(
                                (TILE_MARGIN.0 + (i as u32 % 3) * (w + TILE_GAP.0)) as i32,
                                (TILE_MARGIN.1 + (i as u32 / 3) * (h + TILE_GAP.1)) as i32,
                            ));
                        (attrs, Place::Tile((i as u32 % 3) * w, (i as u32 / 3) * h))
                    })
                    .collect();
                (plan, 0)
            }
            Mode::Window => (
                vec![(
                    Window::default_attributes()
                        .with_visible(false)
                        .with_title(crate::NAME)
                        .with_inner_size(winit::dpi::LogicalSize::new(
                            self.options.size.0,
                            self.options.size.1,
                        )),
                    Place::Alone,
                )],
                0,
            ),
            Mode::Preview(_) => (
                vec![(
                    Window::default_attributes()
                        .with_title(format!("{} preview", crate::NAME))
                        .with_decorations(false)
                        .with_visible(false),
                    Place::Alone,
                )],
                0,
            ),
            Mode::Dump { .. }
            | Mode::Bench(_)
            | Mode::Survey { .. }
            | Mode::Search { .. }
            | Mode::Configure { .. } => (Vec::new(), 0),
        }
    }

    fn create_windows(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let (plan, reference) = self.window_plan(event_loop);
        self.reference = reference.min(plan.len().saturating_sub(1));
        let mut windows = Vec::with_capacity(plan.len());
        for (attrs, place) in plan {
            if self.exits_on_input()
                && let (Some(pos), Some(size)) = (attrs.position, attrs.inner_size)
            {
                let pos = pos.to_physical::<f64>(1.0);
                let size = size.to_physical::<f64>(1.0);
                self.covered.push((pos.x, pos.y, size.width, size.height));
            }
            let window = Arc::new(event_loop.create_window(attrs).context("creating window")?);
            present::black_background(&window);
            if let Mode::Preview(parent) = self.options.mode {
                present::embed_in_parent(&window, parent);
            }
            if self.exits_on_input() {
                window.set_cursor_visible(false);
            }
            windows.push((window, place));
        }
        self.attach_all(windows)?;
        self.reveal();
        Ok(())
    }

    /// Show the windows, which stayed hidden while the GPU opened, and draw
    /// the first frame straight away.
    fn reveal(&mut self) {
        let preview = matches!(self.options.mode, Mode::Preview(_));
        for screen in &self.screens {
            if !preview {
                screen.window.set_visible(true);
            }
            if self.exits_on_input() {
                present::simple_fullscreen(&screen.window);
            }
            if !preview {
                screen.window.focus_window();
            }
        }
        self.draw();
    }

    /// Open the GPU and give every window a surface and a display, then
    /// build the world over them. When a graphics API refuses a window's
    /// surface, start over without it.
    fn attach_all(&mut self, windows: Vec<(Arc<Window>, Place)>) -> Result<()> {
        loop {
            self.screens.clear();
            self.simulation = None;
            self.gpu = None;
            let attached = windows
                .iter()
                .enumerate()
                .try_for_each(|(i, (window, place))| {
                    self.add_screen(Arc::clone(window), *place, i)
                });
            match attached {
                Ok(()) => break,
                Err(e) => match e.downcast_ref::<SurfaceRefused>() {
                    Some(SurfaceRefused(backend)) => {
                        tracing::warn!(?backend, "trying the next graphics API");
                        self.excluded |= wgpu::Backends::from(*backend);
                    }
                    None => return Err(e),
                },
            }
        }
        self.build_world();
        Ok(())
    }

    /// The desk over the screens as they are now, and a simulation of it
    /// (from the preset's start).
    fn build_world(&mut self) {
        let Some(gpu) = &self.gpu else { return };
        if self.screens.is_empty() {
            return;
        }
        let rects = (0..self.screens.len()).map(|i| self.rect(i)).collect();
        let desk = Desk::new(rects, self.options.texel);
        let preset = self.current();
        let mut simulation = Simulation::new(
            &gpu.device,
            &gpu.queue,
            &preset.saved.configs[0],
            preset.saved.world,
            desk.canvas,
            desk.entities,
        );
        simulation.set_layout(self.options.layout);
        if !self.options.with.is_empty() || preset.saved.configs.len() > 1 {
            simulation.set_species(&self.species(preset), preset.saved.world);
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
            let mut f = Framing::new(&gpu.device, &gpu.queue, &simulation, &desk, mood);
            f.reset(preset.saved.world.boundary == Boundary::Wrap);
            f
        });
        self.desk = Some(desk);
        self.simulation = Some(simulation);
    }

    fn add_screen(&mut self, window: Arc<Window>, place: Place, i: usize) -> Result<()> {
        let surface = self
            .instance
            .create_surface(Arc::clone(&window))
            .context("creating the surface")?;
        if self.gpu.is_none() {
            self.gpu = Some(Gpu::new(&self.instance, Some(&surface), self.excluded)?);
        }
        let gpu = self.gpu.as_ref().context("no GPU")?;
        let size = window.inner_size();
        let caps = surface.get_capabilities(&gpu.adapter);
        // Like WebGPU's canvas: the tone curve's output goes to the screen
        // unchanged, so prefer a format without the sRGB tag.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .context("surface has no formats")?;
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .context("surface is not supported by the adapter")?;
        config.format = format;
        config.view_formats = vec![];
        config.present_mode = wgpu::PresentMode::AutoVsync;
        if let Err(e) = gpu.configure_surface(&surface, &config) {
            tracing::error!(window = i + 1, backend = ?gpu.backend(), error = format_args!("{e:#}"), "surface refused");
            return Err(SurfaceRefused(gpu.backend()).into());
        }
        tracing::info!(
            window = i + 1,
            ?place,
            ?format,
            width = config.width,
            height = config.height,
            scale = window.scale_factor(),
            "surface"
        );
        let mut display = Display::new(
            &gpu.device,
            &gpu.queue,
            [config.width, config.height],
            format,
        );
        display.mode = self.options.view;
        display.palette = self.palette.clone();
        if self.screens.len() == self.reference {
            self.shown = None;
        }
        self.screens.push(Screen {
            window,
            surface,
            config,
            display,
            place,
            configured: true,
            hidden: false,
        });
        Ok(())
    }

    /// After the driver lost the device: open the GPU again, give every
    /// window a new surface and display, and start the world again.
    fn recover_gpu(&mut self) -> Result<()> {
        tracing::warn!(recoveries = self.recoveries, "rebuilding the GPU state");
        let windows: Vec<(Arc<Window>, Place)> = self
            .screens
            .drain(..)
            .map(|s| (s.window, s.place))
            .collect();
        self.attach_all(windows)?;
        tracing::info!("GPU state rebuilt");
        Ok(())
    }

    /// Run preset `index` (wrapping) from its start.
    fn set_preset(&mut self, index: isize) {
        let n = self.options.presets.len() as isize;
        self.preset = index.rem_euclid(n) as usize;
        self.slot_started = Instant::now();
        let preset = &self.options.presets[self.preset];
        tracing::info!(category = %preset.category, name = %preset.name, "preset");
        let species = self.species(preset);
        if let Some(simulation) = &mut self.simulation {
            simulation.set_species(&species, preset.saved.world);
        }
        if let Some(framing) = &mut self.framing {
            framing.reset(preset.saved.world.boundary == Boundary::Wrap);
        }
        if self.options.subtitles {
            let with: Vec<&Preset> = self.options.with.iter().collect();
            let caption = fluoddity_core::subtitles::of_world(preset, &with);
            let now = self.started.elapsed().as_secs_f64();
            self.captions
                .show(caption, now, fluoddity_core::subtitles::WORLD_SECONDS);
        }
        self.next_palette();
    }

    /// Draw the next random palette, when palettes are on, for every
    /// screen.
    fn next_palette(&mut self) {
        let Some((kind, seed)) = self.options.palette else {
            return;
        };
        let palette = Palette::draw(kind, seed.wrapping_add(self.palettes));
        self.palettes += 1;
        tracing::info!(name = palette.name, stops = palette.stops.len(), "palette");
        for screen in &mut self.screens {
            screen.display.palette = Some(palette.clone());
        }
        self.palette = Some(palette);
    }

    /// Poll the desktop-wide pointer position: true once it has moved a
    /// few pixels from where it was after start-up.
    fn mouse_moved_globally(&mut self) -> bool {
        let Some(pos) = present::global_mouse_position() else {
            return false;
        };
        if self.started.elapsed() < INPUT_GRACE {
            self.global_origin = Some(pos);
            return false;
        }
        if cfg!(windows)
            && !self.covered.is_empty()
            && !self
                .covered
                .iter()
                .any(|&(x, y, w, h)| pos.0 >= x && pos.0 < x + w && pos.1 >= y && pos.1 < y + h)
        {
            self.global_origin = Some(pos);
            return false;
        }
        match self.global_origin {
            None => {
                self.global_origin = Some(pos);
                false
            }
            Some(origin) => {
                let threshold = self.move_threshold();
                let far = moved_far(origin, pos, threshold);
                if far {
                    tracing::info!(
                        detector = "cursor poll",
                        dx = pos.0 - origin.0,
                        dy = pos.1 - origin.1,
                        threshold,
                        "pointer moved"
                    );
                }
                far
            }
        }
    }

    fn move_threshold(&self) -> f64 {
        let scale = self
            .screens
            .first()
            .map_or(1.0, |s| s.window.scale_factor());
        MOVE_THRESHOLD * scale
    }

    /// The checks made once a frame: the time limit, the host's preview
    /// window, the mouse. True when it is exiting.
    fn exit_checks(&mut self, event_loop: &ActiveEventLoop) -> bool {
        if let Some(limit) = self.options.exit_after
            && self.started.elapsed() >= limit
        {
            let fps = self.frames as f64 / self.started.elapsed().as_secs_f64();
            tracing::info!(
                frames = self.frames,
                fps = format_args!("{fps:.1}"),
                "time is up, exiting"
            );
            event_loop.exit();
            return true;
        }
        if let Mode::Preview(parent) = self.options.mode
            && !present::parent_alive(parent)
        {
            tracing::info!("the host's preview window is gone, exiting");
            event_loop.exit();
            return true;
        }
        if self.exits_on_input() && self.mouse_moved_globally() {
            tracing::info!("mouse moved, exiting");
            event_loop.exit();
            return true;
        }
        false
    }

    /// One frame: step the simulation once and draw every screen that has
    /// a texture to draw into.
    fn draw(&mut self) {
        // A window resized (one-window mode): the world changes shape, so
        // it starts again.
        let rects: Vec<Rect> = (0..self.screens.len()).map(|i| self.rect(i)).collect();
        if self.desk.as_ref().is_none_or(|d| d.screens != rects) {
            self.build_world();
            self.slot_started = Instant::now();
        }
        // The showcase: the next preset when this one's slot is over, and
        // the fade through black at both ends.
        let slot = self
            .options
            .interval
            .map(|base| fluoddity_core::showcase::slot(&self.options.presets[self.preset], base));
        if self.options.presets.len() > 1
            && slot.is_some_and(|slot| self.slot_started.elapsed() >= slot)
        {
            self.set_preset(self.preset as isize + 1);
        }
        let mut look = self.options.look;
        look.brightness *= fluoddity_core::showcase::fade(
            self.slot_started.elapsed(),
            slot.filter(|_| self.options.presets.len() > 1),
            self.options.fade,
        );
        let (Some(gpu), Some(desk), Some(simulation)) =
            (&self.gpu, &self.desk, &mut self.simulation)
        else {
            return;
        };
        // The captions, on the primary monitor's screen.
        let now = self.started.elapsed().as_secs_f64();
        let caption = self.captions.at(now);
        if let Some(first) = self.screens.get_mut(self.reference) {
            if caption.map(|c| c.0) != self.shown.as_ref() {
                self.shown = caption.map(|c| c.0.clone());
                first.display.set_caption(self.shown.as_ref());
            }
            first.display.subtitle_opacity = caption.map_or(0.0, |c| c.1);
        }
        let shift = match &mut self.framing {
            Some(framing) => {
                let dt = 1.0 / f64::from(self.options.fps.max(1));
                if let Err(e) = framing.step(&gpu.device, &gpu.queue, dt, false) {
                    tracing::warn!(error = %e, "framing");
                }
                framing.shift()
            }
            None => [0.0; 2],
        };
        let mut textures = Vec::with_capacity(self.screens.len());
        for (i, screen) in self.screens.iter_mut().enumerate() {
            textures.push(acquire(
                gpu,
                &self.instance,
                screen,
                i,
                &mut self.surface_errors,
            ));
        }
        if textures.iter().all(Option::is_none) {
            return;
        }
        let targets: Vec<Option<wgpu::TextureView>> = textures
            .iter()
            .map(|t| {
                t.as_ref()
                    .map(|t| t.texture.create_view(&Default::default()))
            })
            .collect();
        let mut screens: Vec<FrameScreen<'_>> = self
            .screens
            .iter_mut()
            .zip(&targets)
            .enumerate()
            .filter_map(|(i, (screen, target))| {
                let target = target.as_ref()?;
                let view = fluoddity_core::display::View {
                    shift,
                    ..desk.view(i, [screen.config.width, screen.config.height])
                };
                Some(FrameScreen {
                    display: &mut screen.display,
                    view,
                    target,
                })
            })
            .collect();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        frame(
            &mut encoder,
            simulation,
            &mut screens,
            &look,
            self.options.steps,
        );
        drop(screens);
        gpu.queue.submit([encoder.finish()]);
        for (screen, texture) in self.screens.iter().zip(textures) {
            if let Some(texture) = texture {
                screen.window.pre_present_notify();
                gpu.queue.present(texture);
            }
        }
        self.frames += 1;
        if self.frames.is_multiple_of(600) {
            let fps = self.frames as f64 / self.started.elapsed().as_secs_f64();
            tracing::debug!(
                frames = self.frames,
                fps = format_args!("{fps:.1}"),
                "running"
            );
        }
    }

    /// Handle a lost device: rebuild, up to a few times. False when it is
    /// giving up (and exiting).
    fn recover_if_lost(&mut self, event_loop: &ActiveEventLoop) -> bool {
        if !self.gpu.as_ref().is_some_and(Gpu::is_lost) {
            return true;
        }
        const MAX_RECOVERIES: u32 = 3;
        let result = if self.recoveries < MAX_RECOVERIES {
            self.recoveries += 1;
            self.recover_gpu()
        } else {
            Err(anyhow::anyhow!(
                "the GPU device was lost {MAX_RECOVERIES} times"
            ))
        };
        if let Err(e) = result {
            tracing::error!(
                error = format_args!("{e:#}"),
                "giving up on the GPU, exiting"
            );
            event_loop.exit();
            return false;
        }
        true
    }
}

/// The texture screen `i` draws into this frame, if it has one: the
/// surface configured again when it needs it, created again when lost.
fn acquire(
    gpu: &Gpu,
    instance: &wgpu::Instance,
    screen: &mut Screen,
    i: usize,
    surface_errors: &mut u64,
) -> Option<wgpu::SurfaceTexture> {
    if !screen.configured {
        if let Err(e) = gpu.configure_surface(&screen.surface, &screen.config) {
            tracing::debug!(
                window = i + 1,
                error = format_args!("{e:#}"),
                "still unconfigured"
            );
            return None;
        }
        screen.configured = true;
    }
    match screen.surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
            Some(t)
        }
        wgpu::CurrentSurfaceTexture::Outdated => {
            screen.configured = gpu
                .configure_surface(&screen.surface, &screen.config)
                .is_ok();
            None
        }
        wgpu::CurrentSurfaceTexture::Lost => {
            tracing::warn!(window = i + 1, "surface lost, creating it again");
            match instance.create_surface(Arc::clone(&screen.window)) {
                Ok(surface) => {
                    screen.configured = gpu.configure_surface(&surface, &screen.config).is_ok();
                    screen.surface = surface;
                }
                Err(e) => tracing::error!(error = %e, "could not create the surface again"),
            }
            None
        }
        // Hidden or not ready: wait for the next tick of the frame timer.
        wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => None,
        wgpu::CurrentSurfaceTexture::Validation => {
            *surface_errors += 1;
            if *surface_errors <= 10 || surface_errors.is_multiple_of(1000) {
                tracing::error!(
                    window = i + 1,
                    count = *surface_errors,
                    "surface validation error, frame skipped"
                );
            }
            None
        }
    }
}

/// A frame is due (sent by the pacing thread).
#[derive(Debug, Clone, Copy)]
struct Tick;

/// What the pacing thread shares with the app.
#[derive(Debug)]
struct Pace {
    period_us: AtomicU32,
    /// Nothing is drawn (nobody can see it): only look in now and then.
    paused: AtomicBool,
    /// A tick is sent and not yet handled: the next waits for it, so ticks
    /// never queue up while the app is busy and then run as a burst.
    pending: AtomicBool,
}

impl Pace {
    fn new(fps: u32) -> Pace {
        Pace {
            period_us: AtomicU32::new((1.0e6 / f64::from(fps.max(1))).round() as u32),
            paused: AtomicBool::new(false),
            pending: AtomicBool::new(false),
        }
    }

    fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    /// Wait until the next frame is due, a period after the last (`last`,
    /// updated): a steady timer, the vsync'd present keeping it on the
    /// display's refreshes.
    fn wait(&self, last: &mut Instant) {
        if self.paused() {
            // Four looks a second while nothing is drawn.
            std::thread::sleep(Duration::from_millis(250));
            *last = Instant::now();
            return;
        }
        let period = Duration::from_micros(u64::from(self.period_us.load(Ordering::Relaxed)));
        let due = *last + period;
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        }
        let now = Instant::now();
        // Far behind (a stall, a sleep): start the grid again from now.
        *last = if now.duration_since(due) > period * 4 {
            now
        } else {
            due
        };
    }
}

impl ApplicationHandler<Tick> for App {
    /// A thread ticks at the frame rate and every screen is drawn on each
    /// tick (winit's timed wake-ups were too coarse on macOS, as NoSignal
    /// and Drivey found).
    fn user_event(&mut self, event_loop: &ActiveEventLoop, _tick: Tick) {
        self.pace.pending.store(false, Ordering::Release);
        // Nobody can see it (every window hidden, or the displays off):
        // draw nothing, step nothing.
        let unseen = (!self.screens.is_empty() && self.screens.iter().all(|s| s.hidden))
            || power::displays_off();
        if unseen != self.pace.paused() {
            tracing::info!(unseen, "pausing while unseen");
            self.pace.set_paused(unseen);
        }
        if unseen {
            if self
                .options
                .exit_after
                .is_some_and(|limit| self.started.elapsed() >= limit)
            {
                event_loop.exit();
            }
            return;
        }
        if self.exit_checks(event_loop) || !self.recover_if_lost(event_loop) {
            return;
        }
        self.draw();
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.screens.is_empty() {
            return;
        }
        if let Err(e) = self.create_windows(event_loop) {
            self.error = Some(e);
            event_loop.exit();
            return;
        }
        if !self.exits_on_input() {
            tracing::info!(
                windows = self.screens.len(),
                "windows open; n or Space the next preset, p the previous, r restart, t trail view, b motion blur, c another palette, a animal or random palettes, w the rainbow, Esc quits"
            );
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(i) = self.index_of(id) else { return };
        match event {
            // Drawing follows the pacing thread's ticks, not repaints.
            WindowEvent::RedrawRequested => {}
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                tracing::info!(window = i + 1, scale_factor, "display scale changed");
            }
            WindowEvent::Resized(size) => {
                if let Some(gpu) = &self.gpu
                    && size.width > 0
                    && size.height > 0
                {
                    let screen = &mut self.screens[i];
                    screen.config.width = size.width;
                    screen.config.height = size.height;
                    screen.configured = match gpu.configure_surface(&screen.surface, &screen.config)
                    {
                        Ok(()) => true,
                        Err(e) => {
                            tracing::error!(
                                window = i + 1,
                                error = format_args!("{e:#}"),
                                "surface not configured after a resize"
                            );
                            false
                        }
                    };
                    let mode = screen.display.mode;
                    let palette = screen.display.palette.take();
                    screen.display = Display::new(
                        &gpu.device,
                        &gpu.queue,
                        [size.width, size.height],
                        screen.config.format,
                    );
                    screen.display.mode = mode;
                    screen.display.palette = palette;
                    if i == self.reference {
                        // The new display has no caption yet.
                        self.shown = None;
                    }
                }
            }
            WindowEvent::CloseRequested | WindowEvent::Destroyed => event_loop.exit(),
            WindowEvent::Occluded(hidden) => {
                tracing::info!(window = i + 1, hidden, "window occlusion changed");
                self.screens[i].hidden = hidden;
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        physical_key,
                        repeat,
                        state: ElementState::Pressed,
                        ..
                    },
                is_synthetic,
                ..
            } => {
                if self.exits_on_input() {
                    if is_synthetic || repeat || self.started.elapsed() < INPUT_GRACE {
                        tracing::debug!(is_synthetic, repeat, ?logical_key, "ignoring key");
                        return;
                    }
                    if is_modifier(&logical_key) {
                        if !self.modifier_logged {
                            self.modifier_logged = true;
                            tracing::info!(
                                ?logical_key,
                                ?physical_key,
                                "modifier key alone, ignored"
                            );
                        }
                        return;
                    }
                    tracing::info!(?logical_key, ?physical_key, "key pressed, exiting");
                    event_loop.exit();
                    return;
                }
                match logical_key {
                    Key::Named(NamedKey::Escape) => event_loop.exit(),
                    Key::Character(c) if c == "q" => event_loop.exit(),
                    Key::Character(c) if c == "n" => self.set_preset(self.preset as isize + 1),
                    Key::Character(c) if c == "p" => self.set_preset(self.preset as isize - 1),
                    Key::Character(c) if c == "r" => {
                        if let Some(simulation) = &mut self.simulation {
                            simulation.reset();
                            tracing::info!("restart");
                        }
                    }
                    Key::Character(c) if c == "t" => {
                        for screen in &mut self.screens {
                            screen.display.mode = match screen.display.mode {
                                ViewMode::Particles => ViewMode::Trail,
                                ViewMode::Trail => ViewMode::Particles,
                            };
                        }
                    }
                    Key::Character(c) if c == "c" => {
                        if self.options.palette.is_none() {
                            self.options.palette = Some((Kind::Animal, clock_seed()));
                        }
                        self.next_palette();
                    }
                    Key::Character(c) if c == "a" => {
                        let (kind, seed) =
                            self.options.palette.unwrap_or((Kind::Random, clock_seed()));
                        let kind = match kind {
                            Kind::Animal => Kind::Random,
                            Kind::Random => Kind::Animal,
                        };
                        self.options.palette = Some((kind, seed));
                        self.next_palette();
                    }
                    Key::Character(c) if c == "w" => {
                        self.options.palette = None;
                        self.palette = None;
                        for screen in &mut self.screens {
                            screen.display.palette = None;
                        }
                        tracing::info!("rainbow");
                    }
                    Key::Character(c) if c == "b" => {
                        let look = &mut self.options.look;
                        look.motion_blur_samples =
                            if look.motion_blur_samples > 1 { 1 } else { 10 };
                        tracing::info!(samples = look.motion_blur_samples, "motion blur");
                    }
                    Key::Named(NamedKey::Space | NamedKey::ArrowRight | NamedKey::Enter) => {
                        self.set_preset(self.preset as isize + 1);
                    }
                    Key::Named(NamedKey::ArrowLeft) => self.set_preset(self.preset as isize - 1),
                    _ => {}
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => {
                if self.exits_on_input() && self.started.elapsed() >= INPUT_GRACE {
                    tracing::info!(?button, "mouse button, exiting");
                    event_loop.exit();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.exits_on_input() && self.started.elapsed() >= INPUT_GRACE {
                    tracing::info!(?delta, "mouse wheel, exiting");
                    event_loop.exit();
                }
            }
            WindowEvent::Touch(touch) => {
                if self.exits_on_input()
                    && touch.phase == winit::event::TouchPhase::Started
                    && self.started.elapsed() >= INPUT_GRACE
                {
                    tracing::info!("touch, exiting");
                    event_loop.exit();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if !self.exits_on_input() {
                    return;
                }
                let pos = (position.x, position.y);
                if self.started.elapsed() < INPUT_GRACE {
                    self.cursor_origin = Some(pos);
                    return;
                }
                match self.cursor_origin {
                    None => self.cursor_origin = Some(pos),
                    Some(origin) => {
                        let threshold = self.move_threshold();
                        if moved_far(origin, pos, threshold) {
                            tracing::info!(
                                detector = "window event",
                                threshold,
                                "mouse moved, exiting"
                            );
                            event_loop.exit();
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Open the windows and run until the mode's exit condition.
pub fn run(options: Options) -> Result<()> {
    priority::lower_process_priority();
    power::watch();
    priority::lower_thread_priority();
    let event_loop = EventLoop::<Tick>::with_user_event()
        .build()
        .context("creating the event loop")?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let pace = Arc::new(Pace::new(options.fps));
    {
        let proxy = event_loop.create_proxy();
        let pace = Arc::clone(&pace);
        std::thread::Builder::new()
            .name("fluoddity-pace".into())
            .spawn(move || {
                let mut last = Instant::now();
                loop {
                    pace.wait(&mut last);
                    if !pace.pending.swap(true, Ordering::AcqRel) && proxy.send_event(Tick).is_err()
                    {
                        break;
                    }
                }
            })
            .context("starting the pacing thread")?;
    }
    let captions = if options.subtitles {
        let with: Vec<&Preset> = options.with.iter().collect();
        crate::opening(&options.presets[options.preset], &with)
    } else {
        fluoddity_core::subtitles::Timeline::default()
    };
    let palette = options
        .palette
        .map(|(kind, seed)| Palette::draw(kind, seed));
    let mut app = App {
        preset: options.preset,
        palette,
        palettes: 1,
        framing: None,
        captions,
        shown: None,
        reference: 0,
        options,
        instance: fluoddity_gpu::gpu::instance(),
        gpu: None,
        screens: Vec::new(),
        desk: None,
        simulation: None,
        started: Instant::now(),
        slot_started: Instant::now(),
        pace,
        frames: 0,
        cursor_origin: None,
        global_origin: None,
        covered: Vec::new(),
        recoveries: 0,
        surface_errors: 0,
        excluded: wgpu::Backends::empty(),
        modifier_logged: false,
        error: None,
    };
    event_loop.run_app(&mut app).context("event loop")?;
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_alone_do_not_count() {
        for key in [
            NamedKey::Alt,
            NamedKey::AltGraph,
            NamedKey::Control,
            NamedKey::Shift,
            NamedKey::Super,
        ] {
            assert!(is_modifier(&Key::Named(key)), "{key:?}");
        }
        for key in [NamedKey::Escape, NamedKey::Space, NamedKey::Enter] {
            assert!(!is_modifier(&Key::Named(key)), "{key:?}");
        }
        assert!(!is_modifier(&Key::Character("a".into())));
    }

    #[test]
    fn threshold_is_a_radius() {
        assert!(!moved_far((0.0, 0.0), (20.0, 20.0), 30.0));
        assert!(moved_far((0.0, 0.0), (25.0, 25.0), 30.0));
    }

    #[test]
    fn test_windows_fill_the_screen_three_to_a_row() {
        let retina = Some(PhysicalSize::new(3024, 1964));
        assert_eq!(tile_size(retina, 3), (968, 605));
        assert_eq!(tile_size(retina, 6), (968, 605));
        let (w, h) = tile_size(retina, 9);
        assert!(3 * h + 2 * TILE_MARGIN.1 + 2 * TILE_GAP.1 <= 1964 && w < 968);
        assert_eq!(tile_size(None, 3), TILE);
        assert_eq!(tile_size(Some(PhysicalSize::new(800, 600)), 3), TILE);
    }
}
