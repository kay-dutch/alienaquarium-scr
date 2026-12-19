//! Alien Aquarium as a macOS screen saver: a `ScreenSaverView` subclass
//! that legacyScreenSaver loads from `AlienAquarium.saver`. Adapted from
//! Matrix Dreams' saver view (matrixdreams-scr, itself from Drivey's and
//! NoSignal's; MIT; portions copyright (c) 2026 kay-dutch).
//!
//! macOS creates one view per screen in the same process. Unlike Matrix
//! Dreams' rain, a pure function of time each view can draw alone, the
//! aquarium is one stateful world over every screen switched on (the
//! desk), stepped once a frame: a process-wide [`Aquarium`] holds the GPU,
//! the [`Show`] and every screen registered with it, and whichever view's
//! tick comes first when a frame is due draws all the screens in one
//! [`Show::frame`]; the others find it drawn and return. A screen switched
//! off in the settings stays black; the preview in System Settings is a
//! world of its own. Frames go to the screen as IOSurfaces on the view's
//! layer (`surface.rs`), or as bitmaps drawn in `drawRect:` when that
//! fails. Logs go to stderr, to the unified log and to
//! `$HOME/Library/Logs/AlienAquarium/saver.log` in the host's sandbox
//! container.

#![cfg(target_os = "macos")]

mod surface;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use fluoddity_core::desk::{Desk, Rect};
use fluoddity_core::settings::{
    FPS_CHOICES, FramingChoice, INTERVAL_CHOICES, LookChoice, PaletteChoice, Play, Settings,
    SizeChoice, SpeedChoice, fps_label,
};
use fluoddity_gpu::offscreen::DUMP_FORMAT;
use fluoddity_gpu::show::{Output, Show, ShowOptions};
use fluoddity_gpu::{Display, Gpu, Offscreen};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    sel,
};
use objc2_app_kit::{
    NSBackingStoreType, NSBitmapImageRep, NSButton, NSColor, NSControlStateValueOff,
    NSControlStateValueOn, NSDeviceRGBColorSpace, NSFont, NSMenuItem, NSPanel, NSPopUpButton,
    NSScreen, NSTextAlignment, NSTextField, NSView, NSWindow, NSWindowOcclusionState,
    NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSDistributedNotificationCenter, NSNotification, NSNumber, NSObject,
    NSObjectProtocol, NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString,
    NSTimeInterval, NSURL,
};
use objc2_quartz_core::{CADisplayLink, CAFrameRateRange};
use objc2_screen_saver::ScreenSaverView;

/// The product's name, on the title card and the Options sheet.
const NAME: &str = "Alien Aquarium";

/// One device for every view in the process.
static GPU: Mutex<Option<Arc<Gpu>>> = Mutex::new(None);

/// The shared device.
fn gpu() -> Result<Arc<Gpu>> {
    let mut guard = GPU
        .lock()
        .map_err(|_| anyhow::anyhow!("GPU lock poisoned"))?;
    if let Some(gpu) = &*guard {
        return Ok(Arc::clone(gpu));
    }
    let gpu = Arc::new(Gpu::headless()?);
    *guard = Some(Arc::clone(&gpu));
    Ok(gpu)
}

/// The screens left to right, as the settings count them.
fn screens_left_to_right(mtm: MainThreadMarker) -> Vec<Retained<NSScreen>> {
    let mut screens: Vec<Retained<NSScreen>> = NSScreen::screens(mtm).iter().collect();
    screens.sort_by(|a, b| {
        let (fa, fb) = (a.frame(), b.frame());
        fa.origin
            .x
            .total_cmp(&fb.origin.x)
            .then(fa.origin.y.total_cmp(&fb.origin.y))
    });
    screens
}

/// The screens switched on, left to right: each one's rectangle on the
/// desk and its AppKit origin (which names it), and the reference screen
/// (the primary's, where the captions show).
#[derive(Debug, Clone, PartialEq)]
struct Placement {
    rects: Vec<Rect>,
    origins: Vec<NSPoint>,
    reference: usize,
}

impl Placement {
    /// The desktop's screens that `settings` switch on.
    fn of_desktop(settings: &Settings, mtm: MainThreadMarker) -> Placement {
        let all = screens_left_to_right(mtm);
        let on = settings.screens_on(all.len());
        let screens: Vec<Retained<NSScreen>> = all
            .into_iter()
            .enumerate()
            .filter(|(i, _)| on[*i])
            .map(|(_, s)| s)
            .collect();
        // AppKit counts up from the bottom of the primary screen; the desk
        // counts down from its top.
        let top = NSScreen::screens(mtm)
            .iter()
            .next()
            .map_or(0.0, |s| s.frame().size.height);
        let rects = screens
            .iter()
            .map(|s| {
                let f = s.frame();
                Rect::new(
                    f.origin.x,
                    top - f.origin.y - f.size.height,
                    f.size.width,
                    f.size.height,
                )
            })
            .collect();
        let origins: Vec<NSPoint> = screens.iter().map(|s| s.frame().origin).collect();
        let reference = origins
            .iter()
            .position(|o| o.x == 0.0 && o.y == 0.0)
            .unwrap_or(0);
        Placement {
            rects,
            origins,
            reference,
        }
    }

    /// The preview's: one screen the size of the view.
    fn single(width: f64, height: f64) -> Placement {
        Placement {
            rects: vec![Rect::new(0.0, 0.0, width, height)],
            origins: vec![NSPoint::new(0.0, 0.0)],
            reference: 0,
        }
    }

    /// The index on the desk of the screen at `origin`.
    fn index_of(&self, origin: NSPoint) -> Option<usize> {
        self.origins.iter().position(|o| *o == origin)
    }
}

/// Where a registered screen's frames go.
#[derive(Debug)]
enum Target {
    /// Straight to the screen as IOSurfaces on a layer.
    Layer(surface::SurfaceChain),
    /// Read back into `rgba` and drawn by the view's `drawRect:`; the
    /// fallback, and `ALIEN_AQUARIUM_SAVER_FRAMES=bitmap`.
    Bitmap {
        offscreen: Offscreen,
        /// The last frame, tightly packed RGBA8.
        rgba: Vec<u8>,
    },
}

impl Target {
    /// For `view`'s frames of `size` pixels: IOSurfaces unless they cannot
    /// be made or the bitmap path is asked for.
    fn new(gpu: &Gpu, view: &NSView, size: (u32, u32)) -> Target {
        let bitmap = std::env::var("ALIEN_AQUARIUM_SAVER_FRAMES").is_ok_and(|v| v == "bitmap");
        if !bitmap {
            match surface::SurfaceChain::new(gpu, view, size) {
                Ok(chain) => return Target::Layer(chain),
                Err(e) => tracing::warn!(
                    error = format_args!("{e:#}"),
                    "no IOSurface frames; drawing bitmaps instead"
                ),
            }
        }
        Target::Bitmap {
            offscreen: Offscreen::new(gpu, [size.0, size.1]),
            rgba: Vec::new(),
        }
    }

    /// The texture format the display must present in.
    fn format(&self) -> wgpu::TextureFormat {
        match self {
            Target::Layer(_) => surface::FORMAT,
            Target::Bitmap { .. } => DUMP_FORMAT,
        }
    }

    /// Where the next frame is rendered.
    fn view(&self) -> &wgpu::TextureView {
        match self {
            Target::Layer(chain) => chain.target(),
            Target::Bitmap { offscreen, .. } => offscreen.view(),
        }
    }

    /// Size in pixels.
    fn size(&self) -> (u32, u32) {
        match self {
            Target::Layer(chain) => chain.size(),
            Target::Bitmap { offscreen, .. } => {
                let [w, h] = offscreen.size();
                (w, h)
            }
        }
    }

    /// Show the frame just rendered: present the surface, or read the
    /// bitmap back for `drawRect:`.
    fn finish(&mut self, gpu: &Gpu) -> Result<()> {
        match self {
            Target::Layer(chain) => chain.present(gpu),
            Target::Bitmap { offscreen, rgba } => {
                *rgba = offscreen.read(gpu)?;
                Ok(())
            }
        }
    }

    /// The frame last shown, as tightly packed RGBA8 rows.
    fn read_rgba(&self) -> Vec<u8> {
        match self {
            Target::Layer(chain) => chain.read_rgba(),
            Target::Bitmap { rgba, .. } => rgba.clone(),
        }
    }
}

/// One view's screen, drawn by the aquarium.
#[derive(Debug)]
struct Registered {
    id: u64,
    /// The AppKit origin of the view's screen, which names it on the desk.
    origin: NSPoint,
    /// Its index on the desk.
    index: usize,
    display: Display,
    target: Target,
    /// Frames drawn on it.
    frames: u64,
}

/// The world every screen shows: the settings, the show and the screens
/// it draws on. The preview gets one of its own.
#[derive(Debug)]
struct Aquarium {
    /// The settings this aquarium was started with; a change starts a new
    /// one.
    settings: Settings,
    gpu: Arc<Gpu>,
    show: Show,
    /// Points per canvas texel.
    texel: f64,
    /// The desk's screens, as the world was last built over them.
    placement: Option<Placement>,
    screens: Vec<Registered>,
    next_id: u64,
    /// When the last frame was drawn (by any view).
    last_frame: Option<Instant>,
    /// Frames a second now: the setting's, or Auto's 60 or 30 as the
    /// machine allows (asked each tick, answered every few seconds).
    target_fps: u32,
    /// Asked whether Auto can draw at 60.
    machine: fluoddity_gpu::machine::Machine,
    /// Seconds of frames drawn.
    clock: f64,
    /// `ALIEN_AQUARIUM_SAVER_SNAPSHOT=file.png`: every screen written
    /// there (the second as `file-2.png`, and so on) once the frames reach
    /// `ALIEN_AQUARIUM_SAVER_SNAPSHOT_AT` seconds (2.5 by default), for the
    /// test host.
    snapshot: Option<(PathBuf, f64)>,
}

impl Aquarium {
    fn new(is_preview: bool, settings: Settings) -> Result<Aquarium> {
        let gpu = gpu()?;
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64);
        let options = ShowOptions::from_settings(
            &settings,
            &fluoddity_core::preset::shipped(),
            seed,
            (NAME.into(), env!("CARGO_PKG_VERSION").into()),
        );
        tracing::info!(
            play = %settings.play,
            interval = settings.interval,
            palette = ?settings.palette,
            framing = ?settings.framing,
            subtitles = settings.subtitles,
            fps = settings.fps,
            monitors = ?settings.monitors,
            presets = options.presets.len(),
            is_preview,
            "starting the aquarium"
        );
        let snapshot = std::env::var_os("ALIEN_AQUARIUM_SAVER_SNAPSHOT").map(|path| {
            let at = std::env::var("ALIEN_AQUARIUM_SAVER_SNAPSHOT_AT")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(2.5);
            (PathBuf::from(path), at)
        });
        Ok(Aquarium {
            settings,
            gpu,
            texel: options.texel,
            show: Show::new(options),
            placement: None,
            screens: Vec::new(),
            next_id: 1,
            last_frame: None,
            target_fps: fluoddity_core::pace::LIGHT_FPS,
            machine: fluoddity_gpu::machine::Machine::new(),
            clock: 0.0,
            snapshot,
        })
    }

    /// Add `view`'s screen, at `origin` among `placement`'s, drawn in
    /// `size` pixels; the world is built (again) when the desk is new.
    fn register(
        &mut self,
        view: &NSView,
        placement: Placement,
        origin: NSPoint,
        size: (u32, u32),
    ) -> Result<u64> {
        let index = placement
            .index_of(origin)
            .context("the screen is not on the desk")?;
        if self.placement.as_ref() != Some(&placement) {
            self.show.build(
                &self.gpu,
                Desk::new(placement.rects.clone(), self.texel),
                placement.reference,
            );
            // Screens registered before keep their place on the new desk
            // (or show its first screen, if theirs left it).
            for s in &mut self.screens {
                s.index = placement.index_of(s.origin).unwrap_or(0);
            }
            self.placement = Some(placement);
        }
        let target = Target::new(&self.gpu, view, size);
        let (width, height) = target.size();
        let display = Display::new(
            &self.gpu.device,
            &self.gpu.queue,
            [width, height],
            target.format(),
        );
        let id = self.next_id;
        self.next_id += 1;
        tracing::info!(
            id,
            width,
            height,
            screen = index,
            screens = self.placement.as_ref().map_or(0, |p| p.rects.len()),
            bitmap = matches!(target, Target::Bitmap { .. }),
            "screen registered"
        );
        self.screens.push(Registered {
            id,
            origin,
            index,
            display,
            target,
            frames: 0,
        });
        Ok(id)
    }

    fn unregister(&mut self, id: u64) {
        self.screens.retain(|s| s.id != id);
        tracing::info!(id, left = self.screens.len(), "screen unregistered");
    }

    fn screen_mut(&mut self, id: u64) -> Option<&mut Registered> {
        self.screens.iter_mut().find(|s| s.id == id)
    }

    /// Screen `id` drawn in `size` pixels from now on.
    fn resize(&mut self, id: u64, size: (u32, u32)) {
        let gpu = Arc::clone(&self.gpu);
        let Some(s) = self.screen_mut(id) else {
            return;
        };
        if size.0 == 0 || size.1 == 0 || size == s.target.size() {
            return;
        }
        match &mut s.target {
            Target::Layer(chain) => {
                if let Err(e) = chain.resize(&gpu, size) {
                    tracing::error!(
                        error = format_args!("{e:#}"),
                        "could not resize the surfaces"
                    );
                    return;
                }
            }
            Target::Bitmap { offscreen, rgba } => {
                *offscreen = Offscreen::new(&gpu, [size.0, size.1]);
                // The last frame is the old size: nothing to show until
                // the next one.
                rgba.clear();
            }
        }
        s.display = Display::new(&gpu.device, &gpu.queue, [size.0, size.1], s.target.format());
        tracing::info!(id, width = size.0, height = size.1, "resized");
    }

    /// Draw every screen if a frame is due (`1/fps` less 2 ms since the
    /// last, so that the first of the views' ticks draws it); returns
    /// whether it drew.
    fn tick(&mut self) -> bool {
        if self.screens.is_empty() {
            return false;
        }
        let fps = self.settings.fps;
        let constrained = fps == fluoddity_core::pace::AUTO && self.machine.constrained();
        self.target_fps = fluoddity_core::pace::target_fps(fps, constrained);
        let frame = 1.0 / f64::from(self.target_fps.max(1));
        let now = Instant::now();
        let period = frame - 0.002;
        if self
            .last_frame
            .is_some_and(|t| now.duration_since(t).as_secs_f64() < period)
        {
            return false;
        }
        // The show's clock runs on the frames' real spacing, a pause
        // (nobody looking) counting as at most a quarter second.
        let dt = self.last_frame.map_or(0.0, |t| {
            // Snapped to the frame grid: equal steps however the link wakes.
            fluoddity_core::pace::snap(now.duration_since(t).as_secs_f64().min(0.25), frame)
        });
        self.last_frame = Some(now);
        let reference = self.placement.as_ref().map_or(0, |p| p.reference);
        let mut outputs: Vec<Output<'_>> = self
            .screens
            .iter_mut()
            .map(|s| Output {
                display: &mut s.display,
                target: s.target.view(),
                index: s.index,
            })
            .collect();
        self.show.frame(&self.gpu, &mut outputs, reference, dt);
        drop(outputs);
        for s in &mut self.screens {
            match s.target.finish(&self.gpu) {
                Ok(()) => s.frames += 1,
                Err(e) => tracing::error!(id = s.id, error = format_args!("{e:#}"), "frame failed"),
            }
        }
        self.clock += dt;
        let frames = self.show.frames();
        if frames == 1 {
            tracing::info!(screens = self.screens.len(), "first frame rendered");
        }
        if self
            .snapshot
            .as_ref()
            .is_some_and(|(_, at)| self.clock >= *at)
            && let Some((path, _)) = self.snapshot.take()
        {
            self.save_snapshot(&path);
        }
        true
    }

    /// Write every screen's last frame as a PNG: the first to `path`, the
    /// others beside it numbered from 2.
    fn save_snapshot(&self, path: &Path) {
        for (k, s) in self.screens.iter().enumerate() {
            let file = if k == 0 {
                path.to_path_buf()
            } else {
                let stem = path
                    .file_stem()
                    .map_or_else(|| "snapshot".into(), |s| s.to_string_lossy().into_owned());
                path.with_file_name(format!("{stem}-{}.png", k + 1))
            };
            let (w, h) = s.target.size();
            let rgba = s.target.read_rgba();
            match image::save_buffer(&file, &rgba, w, h, image::ExtendedColorType::Rgba8) {
                Ok(()) => tracing::info!(
                    path = %file.display(),
                    screen = s.index,
                    seconds = format_args!("{:.2}", self.clock),
                    frames = self.show.frames(),
                    "saved snapshot"
                ),
                Err(e) => tracing::error!(error = %e, "could not save snapshot"),
            }
        }
    }
}

/// An aquarium as the views share it (on the main thread): screens that
/// leave while it is busy drawing are let go at its next tick.
#[derive(Debug)]
struct Hub {
    aquarium: RefCell<Aquarium>,
    leaving: RefCell<Vec<u64>>,
}

thread_local! {
    /// The aquarium the views on the desktop share.
    static SHARED: RefCell<Option<Rc<Hub>>> = const { RefCell::new(None) };
}

impl Hub {
    /// The shared aquarium, started if there is none alive or the settings
    /// changed since it started (System Settings keeps the saver process
    /// running while the Options sheet saves); or a private one for the
    /// preview.
    fn attach(is_preview: bool, settings: Settings) -> Result<Rc<Hub>> {
        let fresh = |settings| -> Result<Rc<Hub>> {
            Ok(Rc::new(Hub {
                aquarium: RefCell::new(Aquarium::new(is_preview, settings)?),
                leaving: RefCell::new(Vec::new()),
            }))
        };
        if is_preview {
            return fresh(settings);
        }
        SHARED.with(|cell| {
            let reuse = cell
                .borrow()
                .as_ref()
                .filter(|hub| {
                    hub.live() > 0
                        && hub
                            .aquarium
                            .try_borrow()
                            .is_ok_and(|a| a.settings == settings)
                })
                .cloned();
            if let Some(hub) = reuse {
                return Ok(hub);
            }
            let hub = fresh(settings)?;
            *cell.borrow_mut() = Some(Rc::clone(&hub));
            Ok(hub)
        })
    }

    /// Screens registered and not leaving; at zero, the next view starts a
    /// fresh aquarium.
    fn live(&self) -> usize {
        self.aquarium
            .try_borrow()
            .map_or(1, |a| a.screens.len())
            .saturating_sub(self.leaving.borrow().len())
    }

    /// Let screen `id` go, now or at the next tick.
    fn leave(&self, id: u64) {
        match self.aquarium.try_borrow_mut() {
            Ok(mut a) => a.unregister(id),
            Err(_) => self.leaving.borrow_mut().push(id),
        }
    }

    /// Draw a frame on every screen if one is due (see [`Aquarium::tick`]).
    fn tick(&self) -> bool {
        let Ok(mut a) = self.aquarium.try_borrow_mut() else {
            return false;
        };
        for id in self.leaving.take() {
            a.unregister(id);
        }
        a.tick()
    }

    /// Frames drawn on screen `id`.
    fn frames(&self, id: u64) -> u64 {
        self.aquarium
            .try_borrow()
            .ok()
            .and_then(|a| a.screens.iter().find(|s| s.id == id).map(|s| s.frames))
            .unwrap_or(0)
    }

    /// The frame rate asked for.
    fn fps(&self) -> f32 {
        self.aquarium
            .try_borrow()
            .map_or(30.0, |a| a.target_fps as f32)
    }
}

/// What a running view holds: its screen's place in the aquarium.
#[derive(Debug)]
struct State {
    hub: Rc<Hub>,
    id: u64,
    /// Whether its frames are bitmaps for `drawRect:`.
    bitmap: bool,
    /// The screen's frame count when `drawRect:` last showed its bitmap.
    shown: u64,
}

impl Drop for State {
    fn drop(&mut self) {
        self.hub.leave(self.id);
        // The last screen gone: let the world and its GPU memory go too
        // (the host may linger, serving Options); the next view starts a
        // fresh one anyway.
        if self.hub.live() == 0 {
            SHARED.with(|cell| {
                if let Ok(mut shared) = cell.try_borrow_mut()
                    && shared.as_ref().is_some_and(|h| Rc::ptr_eq(h, &self.hub))
                {
                    shared.take();
                }
            });
        }
    }
}

struct Ivars {
    state: RefCell<Option<State>>,
    is_preview: Cell<bool>,
    /// Whether the renderer may be started: cleared after a failure and on
    /// a screen switched off in the settings, which stays black.
    enabled: Cell<bool>,
    /// Whether the host stopped this view (`stopAnimation`) since it last
    /// started it; such a view does not start itself again.
    host_stopped: Cell<bool>,
    /// Whether `drawRect:` started the animation itself (for System
    /// Settings' preview) rather than the host.
    self_started: Cell<bool>,
    /// `animateOneFrame` calls, to check on System Settings now and then.
    ticks: Cell<u64>,
    /// The display link pacing the frames (macOS 14 and later): in step
    /// with the screen, at the rate asked for (see `displayLinkFired:`).
    link: RefCell<Option<Retained<CADisplayLink>>>,
    /// The frame rate the link was last asked for.
    rate: Cell<f32>,
    /// The settings file's modification time when the aquarium was joined,
    /// and when it was last looked at (see `restart_if_settings_changed`).
    settings_stamp: Cell<Option<std::time::SystemTime>>,
    settings_checked: Cell<Option<Instant>>,
}

define_class!(
    // SAFETY:
    // - ScreenSaverView's subclassing requirement is to override
    //   initWithFrame:isPreview:, which we do.
    // - AlienAquariumView does not implement Drop (its ivars do the cleanup).
    #[unsafe(super(ScreenSaverView, NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AlienAquariumView"]
    #[ivars = Ivars]
    struct AlienAquariumView;

    unsafe impl NSObjectProtocol for AlienAquariumView {}

    impl AlienAquariumView {
        #[unsafe(method_id(initWithFrame:isPreview:))]
        fn init_with_frame_is_preview(this: Allocated<Self>, frame: NSRect, is_preview: bool) -> Option<Retained<Self>> {
            let this = this.set_ivars(Ivars {
                state: RefCell::new(None),
                is_preview: Cell::new(is_preview),
                enabled: Cell::new(true),
                host_stopped: Cell::new(false),
                self_started: Cell::new(false),
                ticks: Cell::new(0),
                link: RefCell::new(None),
                rate: Cell::new(0.0),
                settings_stamp: Cell::new(None),
                settings_checked: Cell::new(None),
            });
            // SAFETY: calling the superclass's designated initializer.
            let this: Option<Retained<Self>> = unsafe { msg_send![super(this), initWithFrame: frame, isPreview: is_preview] };
            this.map(|this| {
                let mtm = MainThreadMarker::from(&*this);
                watch_lifecycle(mtm);
                // Where there is no display link (before macOS 14), the
                // host's timer paces the frames at the rate asked for.
                let fps = fluoddity_core::pace::nominal_fps(Settings::load().fps).max(1);
                // SAFETY: plain setter on a fully initialised view.
                unsafe { this.setAnimationTimeInterval(1.0 / f64::from(fps) as NSTimeInterval) };
                tracing::info!(
                    is_preview,
                    width = frame.size.width,
                    height = frame.size.height,
                    "view created"
                );
                this
            })
        }

        #[unsafe(method(hasConfigureSheet))]
        fn has_configure_sheet(&self) -> bool {
            true
        }

        #[unsafe(method_id(configureSheet))]
        fn configure_sheet(&self) -> Option<Retained<NSWindow>> {
            let mtm = MainThreadMarker::from(self);
            // A fresh sheet on every click: a window kept from an earlier
            // click can come back frozen once the host has wedged. One
            // Options sheet at a time: an earlier one still up here saves
            // and closes first, and any other host is told to do the same.
            let stale = SHEET.with(|cell| {
                cell.borrow().as_ref().is_some_and(|old| old.save_if_open("a newer sheet here"))
            });
            announce_options();
            let sheet = SettingsSheet::new(Settings::load(), mtm);
            let window = sheet.window();
            // The host may release this view as soon as it has the window,
            // and the sheet's controls hold their target weakly, so the
            // controller lives in `SHEET`, not in the view.
            let previous = SHEET.with(|cell| cell.borrow_mut().replace(sheet));
            drop(previous);
            SERVED_OPTIONS.store(true, std::sync::atomic::Ordering::Relaxed);
            tracing::info!(stale, window = window.windowNumber(), "settings sheet requested");
            SHEET.with(|cell| {
                if let Some(sheet) = cell.borrow().as_ref() {
                    sheet.check_shown_later();
                }
            });
            Some(window)
        }

        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool {
            true
        }

        #[unsafe(method(startAnimation))]
        fn start_animation(&self) {
            // SAFETY: calling the superclass implementation.
            let _: () = unsafe { msg_send![super(self), startAnimation] };
            self.ivars().host_stopped.set(false);
            self.ivars().self_started.set(false);
            self.ivars().enabled.set(true);
            tracing::info!(in_window = self.window().is_some(), "startAnimation");
            self.ensure_state();
            self.start_display_link();
        }

        #[unsafe(method(stopAnimation))]
        fn stop_animation(&self) {
            // SAFETY: calling the superclass implementation.
            let _: () = unsafe { msg_send![super(self), stopAnimation] };
            self.ivars().host_stopped.set(true);
            self.stop_display_link();
            // Leave the aquarium; a later startAnimation joins or starts
            // one again. The host does not always destroy views it stops.
            let had = self.ivars().state.borrow_mut().take().is_some();
            tracing::info!(had_screen = had, "stopAnimation");
        }

        #[unsafe(method(removeFromSuperview))]
        fn remove_from_superview(&self) {
            // The host sometimes removes a view without ever stopping it.
            self.stop_display_link();
            let had = self.ivars().state.borrow_mut().take().is_some();
            tracing::info!(had_screen = had, "removeFromSuperview");
            // SAFETY: calling the superclass implementation.
            let _: () = unsafe { msg_send![super(self), removeFromSuperview] };
        }

        #[unsafe(method(viewDidMoveToWindow))]
        fn view_did_move_to_window(&self) {
            // SAFETY: calling the superclass implementation.
            let _: () = unsafe { msg_send![super(self), viewDidMoveToWindow] };
            // Out of every window: the host has dropped the view, perhaps
            // without stopping or removing it. The display link holds the
            // view (and the view the link) until stopped, so stop it here,
            // and leave the aquarium: a view that stays around must not
            // keep the shared one alive for the next one to join.
            if self.window().is_none() {
                self.stop_display_link();
                let had = self.ivars().state.borrow_mut().take().is_some();
                tracing::info!(had_screen = had, "out of the window");
            }
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            // SAFETY: calling the superclass implementation.
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.resize();
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn view_did_change_backing_properties(&self) {
            // SAFETY: calling the superclass implementation.
            let _: () = unsafe { msg_send![super(self), viewDidChangeBackingProperties] };
            self.resize();
        }

        #[unsafe(method(animateOneFrame))]
        fn animate_one_frame(&self) {
            let ticks = self.ivars().ticks.get() + 1;
            self.ivars().ticks.set(ticks);
            // An animation started for System Settings' preview ends with
            // System Settings (checked about every two seconds, at
            // whatever interval the host calls).
            // SAFETY: plain getter on a fully initialised view.
            let interval = unsafe { self.animationTimeInterval() };
            let every = (2.0 / interval.max(0.001)).round().max(1.0) as u64;
            if self.ivars().self_started.get() && ticks.is_multiple_of(every) && !system_settings_running() {
                tracing::info!("System Settings closed: stopping the preview's animation");
                // SAFETY: plain call on a fully initialised view, on the main
                // thread; no borrow of the view's state is held here.
                unsafe { self.stopAnimation() };
                return;
            }
            self.restart_if_settings_changed();
            self.ensure_state();
            // With a display link, it draws; the host's calls only keep
            // house. A view that had no screen when started gets its link
            // now.
            self.start_display_link();
            if self.ivars().link.borrow().is_some() {
                return;
            }
            self.tick();
        }

        /// A frame may be due on this view's screen: draw every screen if
        /// it is, then follow the rate asked for.
        #[unsafe(method(displayLinkFired:))]
        fn display_link_fired(&self, link: &CADisplayLink) {
            let Some(fps) = self.ivars().state.borrow().as_ref().map(|s| s.hub.fps()) else {
                return;
            };
            self.tick();
            if fps != self.ivars().rate.get() {
                tracing::info!(fps, "frame rate");
                link.setPreferredFrameRateRange(frame_rate_range(fps));
                self.ivars().rate.set(fps);
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            // The System Settings preview is often served by a host that only
            // draws the view and never starts it; a view on screen that the
            // host has not stopped starts its own animation, only while
            // System Settings is open (found in NoSignal).
            // SAFETY: plain query on a fully initialised view.
            let animating = unsafe { self.isAnimating() };
            if !animating
                && !self.ivars().host_stopped.get()
                && bounds.size.width >= 1.0
                && bounds.size.height >= 1.0
                && self.window().is_some_and(|w| w.isVisible())
                && system_settings_running()
            {
                tracing::info!("drawn but never started: starting the animation for System Settings");
                self.ivars().self_started.set(true);
                // SAFETY: plain call on a fully initialised view, on the main
                // thread; no borrow of the view's state is held here.
                unsafe { self.startAnimation() };
            }
            self.restart_if_settings_changed();
            // A view the host stopped stays out of the aquarium (black)
            // until it is started again, rather than joining for one draw.
            if !self.ivars().host_stopped.get() {
                self.ensure_state();
            }
            // try_: a draw AppKit asks for while a frame holds the state
            // (presenting commits a CATransaction) is skipped.
            let Ok(mut guard) = self.ivars().state.try_borrow_mut() else {
                return;
            };
            let Some(state) = guard.as_mut() else {
                fill_black(bounds);
                return;
            };
            // The host drives the drawing itself (it never started this
            // view), or nothing new arrived since the last draw: render
            // the next frame here and now, if one is due.
            // SAFETY: plain query on a fully initialised view.
            let animating = unsafe { self.isAnimating() };
            if !animating || (state.bitmap && state.hub.frames(state.id) == state.shown) {
                state.hub.tick();
            }
            if !state.bitmap {
                // Frames on the layer are on screen already.
                fill_black(bounds);
                return;
            }
            state.shown = state.hub.frames(state.id);
            let Ok(mut aquarium) = state.hub.aquarium.try_borrow_mut() else {
                return;
            };
            let Some(Registered {
                target: Target::Bitmap { offscreen, rgba },
                ..
            }) = aquarium.screen_mut(state.id)
            else {
                fill_black(bounds);
                return;
            };
            // Only a frame of exactly the current size (a resize clears it).
            let [w, h] = offscreen.size();
            if rgba.len() != w as usize * h as usize * 4 {
                fill_black(bounds);
                return;
            }
            let mut planes: [*mut u8; 5] = [
                rgba.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ];
            // SAFETY: the plane points at `w * h * 4` initialised bytes that
            // stay alive (borrowed from the aquarium) for the whole draw,
            // and the geometry arguments describe exactly that buffer.
            let rep = unsafe {
                NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                    NSBitmapImageRep::alloc(),
                    planes.as_mut_ptr(),
                    w as isize,
                    h as isize,
                    8,
                    4,
                    true,
                    false,
                    NSDeviceRGBColorSpace,
                    (w * 4) as isize,
                    32,
                )
            };
            if let Some(rep) = rep {
                rep.drawInRect(bounds);
            }
        }
    }
);

/// Fill `bounds` with black, in `drawRect:`.
fn fill_black(bounds: NSRect) {
    NSColor::blackColor().setFill();
    objc2_app_kit::NSRectFill(bounds);
}

impl AlienAquariumView {
    /// The size rendered, in device pixels.
    fn backing_size(&self) -> (u32, u32) {
        let size = self.convertSizeToBacking(self.bounds().size);
        (
            size.width.round().max(1.0) as u32,
            size.height.round().max(1.0) as u32,
        )
    }

    /// The view's screen in the aquarium, drawn at the view's size now.
    fn resize(&self) {
        let pixels = self.backing_size();
        // try_: AppKit may call in while a frame holds the state.
        if let Ok(state) = self.ivars().state.try_borrow()
            && let Some(state) = state.as_ref()
            && let Ok(mut aquarium) = state.hub.aquarium.try_borrow_mut()
        {
            aquarium.resize(state.id, pixels);
        }
    }

    /// Draw every screen of the aquarium if a frame is due; a bitmap
    /// screen with a new frame is then redrawn.
    fn tick(&self) {
        let redraw = {
            let Ok(guard) = self.ivars().state.try_borrow() else {
                return;
            };
            let Some(state) = guard.as_ref() else { return };
            state.hub.tick();
            state.bitmap && state.hub.frames(state.id) != state.shown
        };
        if redraw {
            self.setNeedsDisplay(true);
        }
    }

    /// Pace the frames with a display link on this view (macOS 14 and
    /// later): called in step with its screen at the frame rate asked for,
    /// and the system keeps every frame on screen equally long. The host's
    /// timer then only keeps house. Earlier systems keep the host's timer.
    fn start_display_link(&self) {
        if self.ivars().link.borrow().is_some() {
            return;
        }
        let Some(fps) = self.ivars().state.borrow().as_ref().map(|s| s.hub.fps()) else {
            return;
        };
        if !self.respondsToSelector(sel!(displayLinkWithTarget:selector:)) {
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                tracing::info!(
                    "no display link (before macOS 14): the host's timer paces the frames"
                );
            }
            return;
        }
        // SAFETY: the target is this view and the selector one it
        // implements (`displayLinkFired:`, taking the link); the link holds
        // the view until `stop_display_link` invalidates it.
        let link = unsafe { self.displayLinkWithTarget_selector(self, sel!(displayLinkFired:)) };
        link.setPreferredFrameRateRange(frame_rate_range(fps));
        // SAFETY: the main run loop and its common modes, on the main
        // thread.
        unsafe { link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
        self.ivars().rate.set(fps);
        *self.ivars().link.borrow_mut() = Some(link);
        // SAFETY: plain setter on a fully initialised view.
        unsafe { self.setAnimationTimeInterval(HOUSEKEEPING) };
        tracing::info!(fps, "frames paced by the display link");
    }

    fn stop_display_link(&self) {
        if let Some(link) = self.ivars().link.borrow_mut().take() {
            link.invalidate();
        }
    }

    /// Start again with the new settings when the settings file changed
    /// (looked at once a second): Options runs in another process.
    fn restart_if_settings_changed(&self) {
        let iv = self.ivars();
        if iv.state.borrow().is_none() {
            return;
        }
        let now = Instant::now();
        if iv
            .settings_checked
            .get()
            .is_some_and(|t| now.duration_since(t) < Duration::from_secs(1))
        {
            return;
        }
        iv.settings_checked.set(Some(now));
        if settings_stamp() == iv.settings_stamp.get() {
            return;
        }
        tracing::info!("the settings changed: starting again with the new ones");
        // try_: never drop the state under a frame that holds it.
        let Ok(mut state) = iv.state.try_borrow_mut() else {
            return;
        };
        state.take();
        drop(state);
        iv.enabled.set(true);
        self.ensure_state();
    }

    /// Join the aquarium on first use, once the view has an area and a
    /// screen: a view with none is a "ghost" System Settings makes just to
    /// ask for the Options sheet, and starts nothing. A screen switched off
    /// in the settings stays black.
    fn ensure_state(&self) {
        let bounds = self.bounds().size;
        if !self.ivars().enabled.get()
            || self.ivars().state.borrow().is_some()
            || bounds.width < 1.0
            || bounds.height < 1.0
        {
            return;
        }
        let is_preview = self.ivars().is_preview.get();
        let settings = Settings::load();
        let (placement, origin) = if is_preview {
            (
                Placement::single(bounds.width, bounds.height),
                NSPoint::new(0.0, 0.0),
            )
        } else {
            let Some(origin) = self
                .window()
                .and_then(|w| w.screen())
                .map(|s| s.frame().origin)
            else {
                return;
            };
            (
                Placement::of_desktop(&settings, MainThreadMarker::from(self)),
                origin,
            )
        };
        if placement.index_of(origin).is_none() {
            tracing::info!("this screen is switched off: staying black");
            self.ivars().enabled.set(false);
            return;
        }
        self.ivars().settings_stamp.set(settings_stamp());
        let joined = Hub::attach(is_preview, settings).and_then(|hub| {
            let id =
                hub.aquarium
                    .borrow_mut()
                    .register(self, placement, origin, self.backing_size())?;
            let bitmap = hub
                .aquarium
                .borrow_mut()
                .screen_mut(id)
                .is_some_and(|s| matches!(s.target, Target::Bitmap { .. }));
            Ok(State {
                hub,
                id,
                bitmap,
                shown: 0,
            })
        });
        match joined {
            Ok(state) => *self.ivars().state.borrow_mut() = Some(state),
            Err(e) => {
                tracing::error!(
                    error = format_args!("{e:#}"),
                    "could not start the aquarium"
                );
                // Do not retry every frame.
                self.ivars().enabled.set(false);
            }
        }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; Lifecycle does not
    // implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AlienAquariumLifecycle"]
    struct Lifecycle;

    unsafe impl NSObjectProtocol for Lifecycle {}

    impl Lifecycle {
        #[unsafe(method(screenSaverWillStop:))]
        fn screen_saver_will_stop(&self, _note: &NSNotification) {
            leave_host("com.apple.screensaver.willstop");
        }

        #[unsafe(method(systemWillSleep:))]
        fn system_will_sleep(&self, _note: &NSNotification) {
            leave_host("will sleep");
        }

        #[unsafe(method(optionsOpened:))]
        fn options_opened(&self, note: &NSNotification) {
            // Another host's sheet: ours, if it is still up, saves and goes.
            let from = note.object().and_then(|o| o.downcast::<NSString>().ok());
            if from.is_some_and(|pid| pid.to_string() == std::process::id().to_string()) {
                return;
            }
            SHEET.with(|cell| {
                if let Some(sheet) = cell.borrow().as_ref() {
                    sheet.save_if_open("a sheet in another host");
                }
            });
        }
    }
);

thread_local! {
    /// The process's one lifecycle observer, registered by the first view.
    static LIFECYCLE: std::cell::OnceCell<Retained<Lifecycle>> = const { std::cell::OnceCell::new() };
}

/// Quit the host process when the screen saver stops or the Mac goes to
/// sleep.  legacyScreenSaver does not reliably tear a saver down after a
/// run: views it stops are often never destroyed, and the process lingers
/// wedged, so Preview works once and nothing more (Aerial's
/// ScreenSaverMinimal and liquid-glass-screensaver both document it; this
/// is liquid-glass's fix, by way of NoSignal and Matrix Dreams).  The host
/// is disposable: macOS starts a fresh one for the next run, preview or
/// Options.
///
/// Except a host that has served the Options sheet: System Settings keeps
/// its connection to that one, and when it went away under it ("Legacy
/// screen saver did terminate", ViewBridge error 17) Options showed
/// nothing again until System Settings and legacyScreenSaver were
/// restarted.
///
/// And no host at all while System Settings is open: it may be connected to
/// any of them, the one drawing its preview too (NoSignal saw the next
/// Options go to a fresh host and never show after that one quit), and the
/// hosts cannot be told apart.  So only a run started by idle time, with
/// System Settings closed, ends with its host.
fn leave_host(why: &str) {
    if SERVED_OPTIONS.load(std::sync::atomic::Ordering::Relaxed) {
        tracing::info!(why, "staying: this host serves the Options sheet");
        return;
    }
    if system_settings_running() {
        tracing::info!(
            why,
            "staying: System Settings is open and may use this host"
        );
        return;
    }
    tracing::info!(why, "leaving the screen saver host process");
    std::process::exit(0);
}

/// Whether System Settings (still `com.apple.systempreferences`) is running.
fn system_settings_running() -> bool {
    objc2_app_kit::NSRunningApplication::runningApplicationsWithBundleIdentifier(
        &NSString::from_str("com.apple.systempreferences"),
    )
    .count()
        > 0
}

/// The distributed notification a new Options sheet sends, with this
/// process's id as its object (sandboxed hosts may send a string, nothing
/// more), so that other Alien Aquarium hosts save and close theirs.
const OPTIONS_OPENED: &str = "com.kay-dutch.alienaquarium.options-opened";

/// Tell the other Alien Aquarium hosts that this one now shows the Options
/// sheet.
fn announce_options() {
    let pid = NSString::from_str(&std::process::id().to_string());
    // SAFETY: a notification name and a string object, as the distributed
    // centre requires; no user info.
    unsafe {
        NSDistributedNotificationCenter::defaultCenter()
            .postNotificationName_object_userInfo_deliverImmediately(
                &NSString::from_str(OPTIONS_OPENED),
                Some(&pid),
                None,
                true,
            );
    }
}

/// Whether this process has handed System Settings an Options sheet.
static SERVED_OPTIONS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Register the process-wide observer for the saver stopping and for sleep
/// (once; on the main thread).
fn watch_lifecycle(mtm: MainThreadMarker) {
    LIFECYCLE.with(|cell| {
        cell.get_or_init(|| {
            let this = Lifecycle::alloc(mtm).set_ivars(());
            // SAFETY: NSObject's plain init.
            let this: Retained<Lifecycle> = unsafe { msg_send![super(this), init] };
            // SAFETY: the observer is kept alive in `LIFECYCLE` for the life
            // of the process, and the selectors are methods of its class
            // taking one NSNotification.
            unsafe {
                NSDistributedNotificationCenter::defaultCenter().addObserver_selector_name_object(
                    &this,
                    sel!(screenSaverWillStop:),
                    Some(&NSString::from_str("com.apple.screensaver.willstop")),
                    None,
                );
                NSWorkspace::sharedWorkspace()
                    .notificationCenter()
                    .addObserver_selector_name_object(
                        &this,
                        sel!(systemWillSleep:),
                        Some(objc2_app_kit::NSWorkspaceWillSleepNotification),
                        None,
                    );
                NSDistributedNotificationCenter::defaultCenter().addObserver_selector_name_object(
                    &this,
                    sel!(optionsOpened:),
                    Some(&NSString::from_str(OPTIONS_OPENED)),
                    None,
                );
            }
            tracing::info!("watching for the saver stopping and for sleep");
            this
        });
    });
}

/// The settings file's modification time, if there is one.
fn settings_stamp() -> Option<std::time::SystemTime> {
    std::fs::metadata(Settings::path()?).ok()?.modified().ok()
}

thread_local! {
    /// The latest settings sheet's controller, kept until the next Options
    /// click replaces it.  Only the main thread touches it.
    static SHEET: RefCell<Option<Retained<SettingsSheet>>> = const { RefCell::new(None) };
}

/// The collections the Play popup offers before the worlds: their titles
/// and their `play` values.
const COLLECTIONS: [(&str, &str); 6] = [
    ("Showcase (a quick tour of all, the best first)", "showcase"),
    ("Best", "best"),
    ("Evolution", "evolution"),
    ("Giants", "giants"),
    ("Finds", "finds"),
    ("All", "all"),
];

/// The Colours popup's titles, in its order.
const PALETTES: [(&str, PaletteChoice); 3] = [
    ("Animal palettes", PaletteChoice::Animal),
    ("Random palettes", PaletteChoice::Random),
    ("Rainbow", PaletteChoice::Rainbow),
];

/// The Framing popup's titles, in its order.
const FRAMINGS: [(&str, FramingChoice); 4] = [
    ("Rising", FramingChoice::Rising),
    ("Falling", FramingChoice::Falling),
    ("Thirds", FramingChoice::Thirds),
    ("Off", FramingChoice::Off),
];

/// The Look popup's titles, in its order.
const LOOKS: [(&str, LookChoice); 2] = [
    ("Glow", LookChoice::Glow),
    ("Membranes", LookChoice::Membranes),
];

/// The Speed popup's titles, in its order.
const SPEEDS: [(&str, SpeedChoice); 3] = [
    ("Calm", SpeedChoice::Calm),
    ("Normal", SpeedChoice::Normal),
    ("Lively", SpeedChoice::Lively),
];

/// The Creature size popup's titles, in its order.
const SIZES: [(&str, SizeChoice); 3] = [
    ("Large", SizeChoice::Large),
    ("Normal", SizeChoice::Normal),
    ("Fine", SizeChoice::Fine),
];

/// The controls of the settings sheet.
struct SheetIvars {
    window: Retained<NSWindow>,
    /// What plays: a collection or a world.
    play: Retained<NSPopUpButton>,
    /// The `play` value of each of its items (none for the separator).
    play_values: Vec<Option<String>>,
    interval: Retained<NSPopUpButton>,
    palette: Retained<NSPopUpButton>,
    framing: Retained<NSPopUpButton>,
    look: Retained<NSPopUpButton>,
    speed: Retained<NSPopUpButton>,
    size: Retained<NSPopUpButton>,
    fps: Retained<NSPopUpButton>,
    subtitles: Retained<NSButton>,
    /// One per screen, left to right. They tick and untick freely, in any
    /// order; with none ticked, Save saves the first on
    /// (`Settings::normalized`, in `write_settings`).
    screens: Vec<Retained<NSButton>>,
    /// The panel the controls moved to when System Settings did not show
    /// the sheet (see `SettingsSheet::check_shown`).
    panel: RefCell<Option<Retained<NSPanel>>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; SettingsSheet does
    // not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AlienAquariumSettingsSheet"]
    #[ivars = SheetIvars]
    struct SettingsSheet;

    unsafe impl NSObjectProtocol for SettingsSheet {}

    impl SettingsSheet {
        #[unsafe(method(save:))]
        fn save(&self, _sender: Option<&AnyObject>) {
            self.write_settings();
            self.close();
        }

        #[unsafe(method(cancel:))]
        fn cancel(&self, _sender: Option<&AnyObject>) {
            self.close();
        }

        #[unsafe(method(reset:))]
        fn reset(&self, _sender: Option<&AnyObject>) {
            self.show(&Settings::default());
            tracing::info!("options reset to the defaults (not saved yet)");
        }

        #[unsafe(method(patreon:))]
        fn patreon(&self, _sender: Option<&AnyObject>) {
            if let Some(url) = NSURL::URLWithString(&NSString::from_str(PATREON_URL)) {
                let opened = NSWorkspace::sharedWorkspace().openURL(&url);
                tracing::info!(url = PATREON_URL, opened, "support link");
            }
        }

        /// A timed look at whether System Settings shows the sheet; `stage`
        /// is the delay as text.
        #[unsafe(method(checkShown:))]
        fn check_shown_selector(&self, stage: &NSString) {
            self.check_shown(&stage.to_string());
        }

        /// While the controls are in the panel: close it once System
        /// Settings has gone.
        #[unsafe(method(watchPanel:))]
        fn watch_panel(&self, _sender: Option<&AnyObject>) {
            if self.ivars().panel.borrow().is_none() {
                return;
            }
            if system_settings_running() {
                self.perform_later(sel!(watchPanel:), None, 0.5);
            } else {
                tracing::info!("System Settings closed: closing the Options panel");
                self.close();
            }
        }

        #[unsafe(method(playChanged:))]
        fn play_changed(&self, _sender: Option<&AnyObject>) {
            self.update_interval();
        }
    }
);

/// The host's timer interval when a display link draws: housekeeping only.
const HOUSEKEEPING: NSTimeInterval = 0.25;

/// A display link's range for exactly `fps` frames a second.
fn frame_rate_range(fps: f32) -> CAFrameRateRange {
    CAFrameRateRange {
        minimum: fps,
        maximum: fps,
        preferred: fps,
    }
}

impl SettingsSheet {
    /// Build the sheet showing `settings`.
    fn new(settings: Settings, mtm: MainThreadMarker) -> Retained<Self> {
        let all = screens_left_to_right(mtm);
        let screen_rows = all.len().max(1).div_ceil(4);
        let (w, h) = (440.0, 520.0 + 24.0 * (screen_rows - 1) as f64);
        // SAFETY: a plain titled panel; the style and backing values are
        // ordinary constants.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h)),
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // A window made from Rust must not release itself on close: the
        // `Retained` here owns it.
        // SAFETY: turning the flag off is what makes holding the window in a
        // `Retained` sound; it is set before anything can close the window.
        unsafe { window.setReleasedWhenClosed(false) };
        let content = window.contentView().expect("a window has a content view");
        let label = |text: &str, x: f64, y: f64, width: f64| {
            let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
            l.setFrame(NSRect::new(NSPoint::new(x, y), NSSize::new(width, 20.0)));
            content.addSubview(&l);
        };
        let popup = |x: f64, y: f64, width: f64| {
            let p = NSPopUpButton::initWithFrame_pullsDown(
                NSPopUpButton::alloc(mtm),
                NSRect::new(NSPoint::new(x, y), NSSize::new(width, 26.0)),
                false,
            );
            content.addSubview(&p);
            p
        };
        let with_items = |p: Retained<NSPopUpButton>, items: &[&str], selected: usize| {
            for item in items {
                p.addItemWithTitle(&NSString::from_str(item));
            }
            p.selectItemAtIndex(selected as isize);
            p
        };
        let checkbox = |title: &str, x: f64, y: f64, width: f64, on: bool| {
            // SAFETY: no target needed: its state is read on Save.
            let b = unsafe {
                NSButton::checkboxWithTitle_target_action(
                    &NSString::from_str(title),
                    None,
                    None,
                    mtm,
                )
            };
            b.setFrame(NSRect::new(NSPoint::new(x, y), NSSize::new(width, 26.0)));
            b.setState(if on {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
            content.addSubview(&b);
            b
        };

        let title = NSTextField::labelWithString(
            &NSString::from_str(&format!("{NAME} v{}", env!("CARGO_PKG_VERSION"))),
            mtm,
        );
        title.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
        title.setAlignment(NSTextAlignment::Center);
        title.setFrame(NSRect::new(
            NSPoint::new(20.0, h - 34.0),
            NSSize::new(w - 40.0, 22.0),
        ));
        content.addSubview(&title);

        let mut y = h - 76.0;
        label("Play", 20.0, y + 3.0, 140.0);
        // The collections, a separator, then every world by name. Items go
        // through the menu: the popup's own adding drops repeated titles.
        let play = popup(160.0, y, 260.0);
        let mut play_values: Vec<Option<String>> = Vec::new();
        let menu = play.menu().expect("a popup has a menu");
        let add = |title: &str| {
            // SAFETY: no action; an empty key equivalent.
            unsafe {
                menu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(title),
                    None,
                    &NSString::from_str(""),
                );
            }
        };
        for (title, value) in COLLECTIONS {
            add(title);
            play_values.push(Some(value.to_owned()));
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        play_values.push(None);
        let presets = fluoddity_core::preset::shipped();
        let mut names: Vec<&str> = presets.iter().map(|p| p.name.as_str()).collect();
        names.sort_by_key(|n| n.to_lowercase());
        for name in names {
            add(name);
            play_values.push(Some(name.to_owned()));
        }
        let playing = Play::parse(&settings.play, &presets);
        let selected = play_values
            .iter()
            .position(|v| v.as_deref() == Some(playing.name()))
            .unwrap_or(0);
        play.selectItemAtIndex(selected as isize);

        y -= 40.0;
        label("Each world", 20.0, y + 3.0, 140.0);
        let interval_items: Vec<String> = INTERVAL_CHOICES
            .iter()
            .map(|&m| {
                if m == 1 {
                    "1 minute".to_owned()
                } else {
                    format!("{m} minutes")
                }
            })
            .collect();
        let interval_refs: Vec<&str> = interval_items.iter().map(String::as_str).collect();
        let interval = with_items(
            popup(160.0, y, 260.0),
            &interval_refs,
            INTERVAL_CHOICES
                .iter()
                .position(|&m| m == settings.interval)
                .unwrap_or(2),
        );

        y -= 40.0;
        label("Colours", 20.0, y + 3.0, 140.0);
        let palette = with_items(
            popup(160.0, y, 260.0),
            &PALETTES.map(|(t, _)| t),
            PALETTES
                .iter()
                .position(|(_, p)| *p == settings.palette)
                .unwrap_or(0),
        );

        y -= 40.0;
        label("Framing", 20.0, y + 3.0, 140.0);
        let framing = with_items(
            popup(160.0, y, 260.0),
            &FRAMINGS.map(|(t, _)| t),
            FRAMINGS
                .iter()
                .position(|(_, f)| *f == settings.framing)
                .unwrap_or(0),
        );

        y -= 40.0;
        label("Look", 20.0, y + 3.0, 140.0);
        let look = with_items(
            popup(160.0, y, 260.0),
            &LOOKS.map(|(t, _)| t),
            LOOKS
                .iter()
                .position(|(_, l)| *l == settings.look)
                .unwrap_or(0),
        );

        y -= 40.0;
        label("Speed", 20.0, y + 3.0, 140.0);
        let speed = with_items(
            popup(160.0, y, 260.0),
            &SPEEDS.map(|(t, _)| t),
            SPEEDS
                .iter()
                .position(|(_, v)| *v == settings.speed)
                .unwrap_or(1),
        );

        y -= 40.0;
        label("Creature size", 20.0, y + 3.0, 140.0);
        let size = with_items(
            popup(160.0, y, 260.0),
            &SIZES.map(|(t, _)| t),
            SIZES
                .iter()
                .position(|(_, v)| *v == settings.size)
                .unwrap_or(1),
        );

        y -= 40.0;
        label("Frame rate", 20.0, y + 3.0, 140.0);
        let fps_items: Vec<String> = FPS_CHOICES.iter().map(|&f| fps_label(f)).collect();
        let fps_refs: Vec<&str> = fps_items.iter().map(String::as_str).collect();
        let fps = with_items(
            popup(160.0, y, 260.0),
            &fps_refs,
            FPS_CHOICES
                .iter()
                .position(|&f| f == settings.fps)
                .unwrap_or(0),
        );

        y -= 40.0;
        label("Subtitles", 20.0, y + 3.0, 140.0);
        let subtitles = checkbox("On", 160.0, y, 60.0, settings.subtitles);

        y -= 40.0;
        label("Screens", 20.0, y + 3.0, 140.0);
        // One checkbox per screen, left to right as the desktop has them,
        // the primary marked; four to a row.
        let primary = all
            .iter()
            .position(|s| s.frame().origin.x == 0.0 && s.frame().origin.y == 0.0)
            .unwrap_or(0);
        let on = settings.screens_on(all.len().max(1));
        // Each box after the last by its own width: "1 (main)" at a fixed
        // spacing overlapped box 2.
        let mut next_x = 160.0;
        let screens: Vec<Retained<NSButton>> = (0..all.len().max(1))
            .map(|i| {
                let title = if i == primary {
                    format!("{} (main)", i + 1)
                } else {
                    (i + 1).to_string()
                };
                let (col, row) = (i % 4, i / 4);
                if col == 0 {
                    next_x = 160.0;
                }
                let width = if i == primary { 90.0 } else { 50.0 };
                let b = checkbox(&title, next_x, y - row as f64 * 24.0, width, on[i]);
                next_x += width + 6.0;
                b
            })
            .collect();

        let this = Self::alloc(mtm).set_ivars(SheetIvars {
            window,
            play,
            play_values,
            interval,
            palette,
            framing,
            look,
            speed,
            size,
            fps,
            subtitles,
            screens,
            panel: RefCell::new(None),
        });
        // SAFETY: NSObject's plain init.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        // SAFETY: the target is `this`, kept alive in `SHEET` until the
        // next sheet replaces this one, after this sheet has ended.
        unsafe {
            let iv = this.ivars();
            iv.play.setTarget(Some(&this));
            iv.play.setAction(Some(sel!(playChanged:)));
        }
        this.update_interval();

        let button = |title: &str, x: f64, action: objc2::runtime::Sel| {
            // SAFETY: the target is `this`, kept alive in `SHEET`.
            let b = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(title),
                    Some(&this),
                    Some(action),
                    mtm,
                )
            };
            b.setFrame(NSRect::new(NSPoint::new(x, 36.0), NSSize::new(96.0, 32.0)));
            content.addSubview(&b);
            b
        };
        // Reset on the left: every control to the defaults, saved only by
        // Save (Cancel still backs out).
        button("Reset", 20.0, sel!(reset:));
        let cancel = button("Cancel", w - 220.0, sel!(cancel:));
        let save = button("Save", w - 116.0, sel!(save:));
        save.setKeyEquivalent(&NSString::from_str("\r"));
        cancel.setKeyEquivalent(&NSString::from_str("\u{1b}"));

        // Under the buttons, small: the support link (as in the author's
        // other screen savers).
        // SAFETY: the target is `this`, kept alive like the buttons above.
        let link = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Support this project on Patreon"),
                Some(&this),
                Some(sel!(patreon:)),
                mtm,
            )
        };
        link.setBordered(false);
        link.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        link.setContentTintColor(Some(&NSColor::linkColor()));
        link.setAlignment(NSTextAlignment::Right);
        link.setFrame(NSRect::new(
            NSPoint::new(w - 216.0, 8.0),
            NSSize::new(200.0, 22.0),
        ));
        content.addSubview(&link);

        this
    }

    /// Write the settings as the controls stand.
    fn write_settings(&self) {
        let iv = self.ivars();
        let index = |popup: &NSPopUpButton| popup.indexOfSelectedItem().max(0) as usize;
        let saved = Settings::load();
        let settings = Settings {
            play: iv
                .play_values
                .get(index(&iv.play))
                .cloned()
                .flatten()
                .unwrap_or_else(|| "best".to_owned()),
            interval: INTERVAL_CHOICES
                .get(index(&iv.interval))
                .copied()
                .unwrap_or(saved.interval),
            palette: PALETTES
                .get(index(&iv.palette))
                .map_or(saved.palette, |(_, p)| *p),
            framing: FRAMINGS
                .get(index(&iv.framing))
                .map_or(saved.framing, |(_, f)| *f),
            look: LOOKS.get(index(&iv.look)).map_or(saved.look, |(_, l)| *l),
            speed: SPEEDS
                .get(index(&iv.speed))
                .map_or(saved.speed, |(_, v)| *v),
            size: SIZES.get(index(&iv.size)).map_or(saved.size, |(_, v)| *v),
            fps: FPS_CHOICES
                .get(index(&iv.fps))
                .copied()
                .unwrap_or(saved.fps),
            subtitles: iv.subtitles.state() == NSControlStateValueOn,
            monitors: iv
                .screens
                .iter()
                .map(|b| b.state() == NSControlStateValueOn)
                .collect(),
            ..saved
        }
        .normalized();
        if let Err(e) = settings.save() {
            tracing::error!(error = %e, "could not save settings");
        }
    }

    fn window(&self) -> Retained<NSWindow> {
        self.ivars().window.clone()
    }

    /// The interval only for a collection played at it: one world plays
    /// without end, the showcase's tour has its own short slots.
    /// Set every control to `settings` (Reset: the defaults).
    fn show(&self, settings: &Settings) {
        let iv = self.ivars();
        let presets = fluoddity_core::preset::shipped();
        let playing = Play::parse(&settings.play, &presets);
        let select =
            |p: &NSPopUpButton, i: Option<usize>| p.selectItemAtIndex(i.unwrap_or(0) as isize);
        select(
            &iv.play,
            iv.play_values
                .iter()
                .position(|v| v.as_deref() == Some(playing.name())),
        );
        select(
            &iv.interval,
            INTERVAL_CHOICES
                .iter()
                .position(|&m| m == settings.interval),
        );
        select(
            &iv.palette,
            PALETTES.iter().position(|(_, p)| *p == settings.palette),
        );
        select(
            &iv.framing,
            FRAMINGS.iter().position(|(_, f)| *f == settings.framing),
        );
        select(
            &iv.look,
            LOOKS.iter().position(|(_, l)| *l == settings.look),
        );
        select(
            &iv.speed,
            SPEEDS.iter().position(|(_, v)| *v == settings.speed),
        );
        select(
            &iv.size,
            SIZES.iter().position(|(_, v)| *v == settings.size),
        );
        select(&iv.fps, FPS_CHOICES.iter().position(|&f| f == settings.fps));
        let state = |on: bool| {
            if on {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            }
        };
        iv.subtitles.setState(state(settings.subtitles));
        let on = settings.screens_on(iv.screens.len().max(1));
        for (b, &on) in iv.screens.iter().zip(&on) {
            b.setState(state(on));
        }
        self.update_interval();
    }

    fn update_interval(&self) {
        let iv = self.ivars();
        let index = iv.play.indexOfSelectedItem().max(0) as usize;
        let tour = COLLECTIONS.get(index).is_some_and(|c| c.1 == "showcase");
        iv.interval.setEnabled(index < COLLECTIONS.len() && !tour);
    }

    /// If this sheet is still up, save what it shows and close it, giving
    /// way to `newer`; returns whether it was up.
    fn save_if_open(&self, newer: &str) -> bool {
        let window = self.window();
        let in_panel = self.ivars().panel.borrow().is_some();
        if !in_panel && window.sheetParent().is_none() && !window.isVisible() {
            return false;
        }
        tracing::info!(newer, "an Options sheet still up saves and closes");
        self.write_settings();
        self.close();
        true
    }

    /// Call `selector` on this sheet after `delay` seconds, in every run
    /// loop mode (the host may be in a modal one).
    fn perform_later(&self, selector: objc2::runtime::Sel, arg: Option<&AnyObject>, delay: f64) {
        let modes = NSArray::from_retained_slice(&[NSString::from_str("kCFRunLoopCommonModes")]);
        // SAFETY: `performSelector:withObject:afterDelay:inModes:` retains
        // the receiver and the argument until it fires; `selector` is a
        // method of this class taking one object.
        unsafe {
            let _: () = msg_send![
                self,
                performSelector: selector,
                withObject: arg,
                afterDelay: delay,
                inModes: &*modes
            ];
        }
    }

    /// Look at the sheet 0.1, 0.6 and 1.5 s after handing it over.
    fn check_shown_later(&self) {
        for stage in ["0.1", "0.6", "1.5"] {
            let delay: f64 = stage.parse().expect("a number");
            let arg = NSString::from_str(stage);
            self.perform_later(sel!(checkShown:), Some(&arg), delay);
        }
    }

    /// Whether System Settings shows the sheet; at 0.6 s, if it plainly
    /// does not, move the controls to a panel of our own.
    ///
    /// Apple's bug (macOS 26/27; found by NoSignal, after ascii-reef 1.0.6
    /// and ReMystery): after the screen saver list in System Settings is
    /// closed and opened again, or another saver picked, `configureSheet`
    /// is called and the sheet begun in this process, but it never reaches
    /// System Settings: ViewBridge holds it until the window it is attached
    /// to is joined to a view over there, which no longer happens.  The
    /// pending sheet also keeps the Options button dead until System
    /// Settings restarts.  Ending it frees the button; the panel keeps the
    /// settings reachable.  Shown means any of: the sheet's own window is
    /// on screen (a plain host, like the test harness); System Settings
    /// has an on-screen window of the sheet's size (how macOS 27 shows it,
    /// between 0.1 and 0.6 s after the click); the sheet reports itself
    /// visible (true by 0.6 s when shown, false while it hangs).
    /// `ALIEN_AQUARIUM_SHEET_FORCE_PANEL=1` moves it to the panel anyway.
    fn check_shown(&self, stage: &str) {
        if self.ivars().panel.borrow().is_some() {
            return;
        }
        let window = self.window();
        let Some(parent) = window.sheetParent() else {
            tracing::info!(
                stage,
                visible = window.isVisible(),
                "sheet check: not attached (ended or never begun)"
            );
            return;
        };
        let size = window.frame().size;
        let windows = on_screen_windows();
        let me = i64::from(std::process::id());
        let ours = windows
            .iter()
            .any(|w| w.number == window.windowNumber() as i64);
        let similar: Vec<String> = windows
            .iter()
            .filter(|w| {
                w.pid != me
                    && (w.width - size.width).abs() <= 40.0
                    && (w.height - size.height).abs() <= 60.0
            })
            .map(|w| {
                format!(
                    "{}[{}] {}x{} layer {}",
                    w.owner, w.pid, w.width, w.height, w.layer
                )
            })
            .collect();
        let occluded_visible = window
            .occlusionState()
            .contains(NSWindowOcclusionState::Visible);
        tracing::info!(
            stage,
            ours_on_screen = ours,
            ?similar,
            visible = window.isVisible(),
            occluded_visible,
            parent = parent.windowNumber(),
            "sheet check"
        );
        let forced = std::env::var_os("ALIEN_AQUARIUM_SHEET_FORCE_PANEL").is_some();
        let shown = ours || !similar.is_empty() || occluded_visible;
        if stage == "0.6" && (forced || !shown) {
            self.move_to_panel(&parent, &windows);
        }
    }

    /// End the pending sheet and show its controls in a floating panel over
    /// System Settings.
    fn move_to_panel(&self, parent: &NSWindow, windows: &[WindowInfo]) {
        let mtm = MainThreadMarker::from(self);
        let window = self.window();
        parent.endSheet(&window);
        window.orderOut(None);
        let Some(content) = window.contentView() else {
            return;
        };
        window.setContentView(None);
        let size = content.frame().size;
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), size),
            NSWindowStyleMask::Titled | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: as for the sheet: the `Retained` owns the panel.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setTitle(&NSString::from_str(&format!("{NAME} Options")));
        panel.setContentView(Some(&content));
        panel.setFloatingPanel(true);
        panel.setHidesOnDeactivate(false);
        // NSModalPanelWindowLevel: above System Settings' own windows.
        panel.setLevel(8);
        match system_settings_frame(windows, mtm) {
            Some(frame) => {
                let origin = NSPoint::new(
                    frame.origin.x + (frame.size.width - size.width) / 2.0,
                    frame.origin.y + (frame.size.height - size.height) / 2.0,
                );
                panel.setFrameOrigin(origin);
            }
            None => panel.center(),
        }
        panel.orderFrontRegardless();
        panel.makeKeyWindow();
        tracing::info!(
            panel = panel.windowNumber(),
            "System Settings did not show the sheet: ended it and opened the Options panel"
        );
        self.ivars().panel.replace(Some(panel));
        self.perform_later(sel!(watchPanel:), None, 0.5);
    }

    /// End the sheet the way the host began it, so its completion handler
    /// runs and System Settings can show the sheet again later (or close
    /// the panel the controls moved to).  The controller stays in `SHEET`
    /// until the next click replaces it.
    fn close(&self) {
        if let Some(panel) = self.ivars().panel.take() {
            panel.orderOut(None);
            tracing::info!("Options panel closed");
            return;
        }
        let window = self.ivars().window.clone();
        let parent = window.sheetParent();
        match &parent {
            Some(parent) => parent.endSheet(&window),
            None => window.orderOut(None),
        }
        tracing::info!(had_parent = parent.is_some(), "settings sheet closed");
    }
}

/// One on-screen window, as the window server describes it.
#[derive(Debug)]
struct WindowInfo {
    number: i64,
    pid: i64,
    layer: i64,
    owner: String,
    /// Top-left origin, global coordinates of the window server.
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    /// Returns a CFArray of CFDictionary, owned by the caller.
    fn CGWindowListCopyWindowInfo(
        option: u32,
        relative_to: u32,
    ) -> *mut NSArray<NSDictionary<NSString, AnyObject>>;
}

/// The windows on screen now (window bounds and owners need no permission;
/// titles would, and are not asked for).
fn on_screen_windows() -> Vec<WindowInfo> {
    const ON_SCREEN_ONLY: u32 = 1;
    const EXCLUDE_DESKTOP: u32 = 16;
    // SAFETY: a "Copy" function: the array is ours to release, which
    // `Retained::from_raw` takes over; CFArray and NSArray are toll-free
    // bridged, as are the dictionaries, strings and numbers inside.
    let Some(list) = (unsafe {
        Retained::from_raw(CGWindowListCopyWindowInfo(
            ON_SCREEN_ONLY | EXCLUDE_DESKTOP,
            0,
        ))
    }) else {
        return Vec::new();
    };
    let number = |d: &NSDictionary<NSString, AnyObject>, key: &str| -> f64 {
        d.objectForKey(&NSString::from_str(key))
            .and_then(|o| o.downcast::<NSNumber>().ok())
            .map_or(0.0, |n| n.doubleValue())
    };
    list.iter()
        .map(|d| {
            let bounds = d
                .objectForKey(&NSString::from_str("kCGWindowBounds"))
                .and_then(|o| o.downcast::<NSDictionary>().ok());
            // SAFETY: the bounds dictionary maps the strings X, Y, Width and
            // Height to numbers.
            let bounds: Option<Retained<NSDictionary<NSString, AnyObject>>> =
                bounds.map(|b| unsafe { Retained::cast_unchecked(b) });
            let edge = |key: &str| bounds.as_ref().map_or(0.0, |b| number(b, key));
            WindowInfo {
                number: number(&d, "kCGWindowNumber") as i64,
                pid: number(&d, "kCGWindowOwnerPID") as i64,
                layer: number(&d, "kCGWindowLayer") as i64,
                owner: d
                    .objectForKey(&NSString::from_str("kCGWindowOwnerName"))
                    .and_then(|o| o.downcast::<NSString>().ok())
                    .map_or_else(String::new, |s| s.to_string()),
                x: edge("X"),
                y: edge("Y"),
                width: edge("Width"),
                height: edge("Height"),
            }
        })
        .collect()
}

/// System Settings' main window, in AppKit screen coordinates.
fn system_settings_frame(windows: &[WindowInfo], mtm: MainThreadMarker) -> Option<NSRect> {
    let pids: Vec<i64> =
        objc2_app_kit::NSRunningApplication::runningApplicationsWithBundleIdentifier(
            &NSString::from_str("com.apple.systempreferences"),
        )
        .iter()
        .map(|app| {
            // SAFETY: `processIdentifier` takes nothing and returns a pid_t.
            let pid: i32 = unsafe { msg_send![&*app, processIdentifier] };
            i64::from(pid)
        })
        .collect();
    let main = windows
        .iter()
        .filter(|w| w.layer == 0 && pids.contains(&w.pid))
        .max_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height)))?;
    // The window server counts down from the top of the first screen.
    let top = NSScreen::screens(mtm).iter().next()?.frame().size.height;
    Some(NSRect::new(
        NSPoint::new(main.x, top - main.y - main.height),
        NSSize::new(main.width, main.height),
    ))
}

unsafe extern "C" {
    /// `src/oslog.c`: one line to the unified log, public text.
    fn alien_aquarium_os_log(message: *const std::ffi::c_char);
}

/// Log lines go to stderr, to the unified log (read with `log show
/// --predicate 'subsystem == "com.kay-dutch.alienaquarium"'`) and, when it
/// can be opened, to `$HOME/Library/Logs/AlienAquarium/saver.log`, so that
/// what happens inside the screen-saver host can be read afterwards.
#[derive(Clone)]
struct Tee {
    file: Option<Arc<Mutex<std::fs::File>>>,
}

impl Tee {
    fn open() -> Tee {
        let file = std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join("Library/Logs/AlienAquarium"))
            .and_then(|dir| {
                std::fs::create_dir_all(&dir).ok()?;
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(dir.join("saver.log"))
                    .ok()
            })
            .map(|f| Arc::new(Mutex::new(f)));
        Tee { file }
    }
}

impl std::io::Write for Tee {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        let line = String::from_utf8_lossy(buf);
        let line = line.trim_end();
        if !line.is_empty()
            && let Ok(c) = std::ffi::CString::new(line)
        {
            // SAFETY: a valid NUL-terminated string for the duration of the
            // call; the shim copies it into the log.
            unsafe { alien_aquarium_os_log(c.as_ptr()) };
        }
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

/// `define_class!` creates the Objective-C class lazily, on first use from
/// Rust.  legacyScreenSaver looks the principal class up by name as soon as
/// the bundle loads, so register it from a static initializer.
unsafe extern "C" fn register_class() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("ALIEN_AQUARIUM_LOG").unwrap_or_else(
                |_| {
                    tracing_subscriber::EnvFilter::new(
                        "info,wgpu=warn,wgpu_core=warn,wgpu_hal=warn,naga=warn",
                    )
                },
            ),
        )
        .with_writer(Tee::open())
        .with_target(false)
        .compact()
        .try_init();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        process = std::env::args().next().unwrap_or_default(),
        "AlienAquarium.saver loaded"
    );
    let _ = AlienAquariumView::class();
}

#[used]
#[unsafe(link_section = "__DATA,__mod_init_func")]
static REGISTER_CLASS: unsafe extern "C" fn() = register_class;

/// Where the support link goes (as in the author's other screen savers).
const PATREON_URL: &str = "https://patreon.com/k_dutch";
