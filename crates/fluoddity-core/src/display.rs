//! The display's settings and uniforms: Fluoddity-Web's
//! `prefs/preferences.ts` (the display subset), `camera/cameraUniforms.ts`
//! and `assembler/assemblerUniforms.ts`, without the overlays (field,
//! reticle, line, crop, capture), which a screensaver does not draw.

use crate::config::SimulationConfig;

/// Bytes in `CameraViewUniforms` (`camera.wgsl`, the trail view).
pub const CAMERA_VIEW_UNIFORM_SIZE: usize = 48;
/// Swatch entries in `CamBrushUniforms`.
pub const SWATCH_COUNT: usize = 40;
/// Bytes in `CamBrushUniforms` (`camBrushUniforms.wgsl`, the particle
/// view): the header, the swatches, our palette and our colour merge.
pub const CAM_BRUSH_UNIFORM_SIZE: usize =
    64 + SWATCH_COUNT * 16 + crate::palette::MAX_STOPS * 16 + 16;
/// Where the colour merge's `vec4f` starts in `CamBrushUniforms`, in
/// floats.
const MERGE_AT: usize = 16 + SWATCH_COUNT * 4 + crate::palette::MAX_STOPS * 4;

/// Ours: the colour merge in packed brush uniforms (`colourField.wgsl`):
/// `strength` 0 off; up to 1, how far a particle's colour offset moves to
/// the circular mean of its neighbourhood's, so a creature two species
/// merged into takes one colour rather than their sum's grey.
pub fn set_colour_merge(bytes: &mut [u8], strength: f32) {
    let mut f = Floats(bytes);
    f.f(MERGE_AT, if strength > 0.0 { 1.0 } else { 0.0 });
    f.f(MERGE_AT + 1, strength.clamp(0.0, 1.0));
}
/// Bytes in `AccumulateUniforms`.
pub const ACCUMULATE_UNIFORM_SIZE: usize = 16;
/// Bytes in the bloom passes' uniforms.
pub const BLOOM_UNIFORM_SIZE: usize = 16;
/// Bytes in `FrameAssemblyUniforms`.
pub const FRAME_ASSEMBLY_UNIFORM_SIZE: usize = 144;
/// Levels in the bloom chain (`bloomChain.ts::MIP_LEVELS`).
pub const BLOOM_LEVELS: usize = 5;

/// A particle sprite's half-size, in entity sizes (`SPRITE_SIZE`).
pub const SPRITE_SIZE: f32 = 1.5;
/// A particle sprite's brightness (`PARTICLE_ALPHA`).
pub const PARTICLE_ALPHA: f32 = 0.045;

/// How the frame is finished (Fluoddity-Web's display preferences).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// Linear exposure before the tone curve.
    pub brightness: f32,
    /// asinh tone curve softness (0 is linear).
    pub tonemap_softness: f32,
    /// Renders averaged per displayed frame (motion blur), a target.
    pub motion_blur_samples: u32,
    /// Bloom on.
    pub bloom: bool,
    /// Brightness that blooms.
    pub bloom_threshold: f32,
    /// Bloom added back.
    pub bloom_intensity: f32,
    /// Bloom spread.
    pub bloom_radius: f32,
    /// Ours: the membranes look (bodies' edges lit as skins, insides
    /// dimmed); off, upstream's glow.
    pub membranes: bool,
}

impl Default for Look {
    /// Fluoddity-Web's `DEFAULT_PREFERENCES`.
    fn default() -> Look {
        Look {
            brightness: 2.0,
            tonemap_softness: 2.5,
            motion_blur_samples: 1,
            bloom: true,
            bloom_threshold: 0.2,
            bloom_intensity: 0.1,
            bloom_radius: 1.0,
            membranes: false,
        }
    }
}

/// Where a view looks (`CameraView`): the canvas, the target's size in
/// pixels, and the camera (pan in world units, zoom 1 = the whole world
/// fits).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Canvas texels.
    pub canvas: [u32; 2],
    /// Target pixels.
    pub window: [u32; 2],
    /// The world point at the centre.
    pub pan: [f32; 2],
    /// Magnification.
    pub zoom: f32,
    /// The world drawn shifted by this (world units), wrapped round; zero
    /// but in a world that wraps (see [`crate::framing`]).
    pub shift: [f32; 2],
}

impl View {
    /// The view that shows the world rectangle `centre ± half` (world
    /// units) on a target of `window` pixels, whose aspect should be the
    /// rectangle's: through upstream's letterbox chain, zoom = the world's
    /// half height over the rectangle's on the fitted axis.
    pub fn of_rect(canvas: [u32; 2], window: [u32; 2], centre: [f32; 2], half: [f32; 2]) -> View {
        let extent = crate::sizing::world_half_extent(canvas);
        let canvas_aspect = f64::from(canvas[0]) / f64::from(canvas[1]);
        let window_aspect = f64::from(window[0]) / f64::from(window[1]);
        let zoom = if window_aspect > canvas_aspect {
            extent[1] / f64::from(half[1])
        } else {
            extent[0] / f64::from(half[0])
        };
        View {
            canvas,
            window,
            pan: centre,
            zoom: zoom as f32,
            shift: [0.0; 2],
        }
    }

    /// This view on a target `margin` pixels larger on every side, showing
    /// the same world at the same scale: its inner `window` pixels are this
    /// view's picture. Ours: overscan, so a screen's glow sees the light
    /// just past its edges, as its neighbour does (each display blooms its
    /// own picture; without it the glow stepped at screen edges).
    ///
    /// Upstream's chain keeps pixels square (the world's half extents are
    /// in the canvas's aspect), so one number, pixels per world unit, pins
    /// the new zoom.
    pub fn with_margin(&self, margin: u32) -> View {
        let extent = crate::sizing::world_half_extent(self.canvas);
        let ca = f64::from(self.canvas[0]) / f64::from(self.canvas[1]);
        let [w, h] = self.window.map(f64::from);
        let m = f64::from(margin);
        let (w2, h2) = (w + 2.0 * m, h + 2.0 * m);
        let zoom = f64::from(self.zoom);
        let per_unit = if w / h > ca {
            h / 2.0 * zoom / extent[1]
        } else {
            w / 2.0 * zoom / extent[0]
        };
        let zoom2 = if w2 / h2 > ca {
            2.0 * per_unit * extent[1] / h2
        } else {
            2.0 * per_unit * extent[0] / w2
        };
        View {
            window: [self.window[0] + 2 * margin, self.window[1] + 2 * margin],
            zoom: zoom2 as f32,
            ..*self
        }
    }

    /// The whole world on `window`, letterboxed (zoom 1).
    pub fn whole(canvas: [u32; 2], window: [u32; 2]) -> View {
        View {
            canvas,
            window,
            pan: [0.0, 0.0],
            zoom: 1.0,
            shift: [0.0; 2],
        }
    }

    /// The first 8 floats every view uniform starts with.
    fn write(&self, f: &mut Floats<'_>) {
        f.f(0, self.canvas[0] as f32);
        f.f(1, self.canvas[1] as f32);
        f.f(2, self.window[0] as f32);
        f.f(3, self.window[1] as f32);
        f.f(4, self.pan[0]);
        f.f(5, self.pan[1]);
        f.f(6, self.zoom);
    }
}

/// A record being written, lane by lane.
struct Floats<'a>(&'a mut [u8]);

impl Floats<'_> {
    fn f(&mut self, lane: usize, value: f32) {
        self.0[lane * 4..lane * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn i(&mut self, lane: usize, value: i32) {
        self.0[lane * 4..lane * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
}

/// The trail view's uniforms (`packCameraViewUniforms`).
pub fn pack_camera_view(view: &View) -> [u8; CAMERA_VIEW_UNIFORM_SIZE] {
    let mut bytes = [0; CAMERA_VIEW_UNIFORM_SIZE];
    let mut f = Floats(&mut bytes);
    view.write(&mut f);
    // Ours: the framing shift in `flags.xy`.
    f.f(8, view.shift[0]);
    f.f(9, view.shift[1]);
    bytes
}

/// The particle view's uniforms (`packCamBrushUniforms`, as the studio
/// fills them): colour by cohort or by the rule's output, nothing
/// highlighted, every swatch the config's hue coefficients
/// (`Orchestrator.appearanceFor`); and our `palette` (none: the HSV wheel).
/// Ours: with `slots` (a world of several species), swatch i takes slot
/// i's coefficients, the last slot's past the end; empty: all `config`'s.
pub fn pack_cam_brush(
    view: &View,
    config: &SimulationConfig,
    slots: &[SimulationConfig],
    palette: Option<&crate::palette::Palette>,
    hue_tilt: f32,
) -> Vec<u8> {
    let mut bytes = vec![0; CAM_BRUSH_UNIFORM_SIZE];
    let mut f = Floats(&mut bytes);
    view.write(&mut f);
    // Ours: the hue tilt in `camera.w` (`camBrush.wgsl`), turns.
    f.f(7, hue_tilt);
    f.f(8, SPRITE_SIZE);
    f.f(9, PARTICLE_ALPHA);
    // Ours: the framing shift in `sprite.zw`.
    f.f(10, view.shift[0]);
    f.f(11, view.shift[1]);
    f.i(12, config.color_by_cohort.into());
    f.f(13, -1.0);
    for i in 0..SWATCH_COUNT {
        let base = 16 + i * 4;
        let slot = slots.get(i).or(slots.last()).unwrap_or(config);
        f.f(base + 2, slot.color_sensitivity as f32);
        f.f(base + 3, slot.color_offset as f32);
    }
    if let Some(palette) = palette {
        let stops = &palette.stops[..palette.stops.len().min(crate::palette::MAX_STOPS)];
        f.i(14, stops.len() as i32);
        f.f(15, palette.edge);
        for (i, s) in stops.iter().enumerate() {
            let base = 16 + SWATCH_COUNT * 4 + i * 4;
            f.f(base, s.color[0]);
            f.f(base + 1, s.color[1]);
            f.f(base + 2, s.color[2]);
            f.f(base + 3, s.at);
        }
    }
    bytes
}

/// The accumulator's uniforms: the weight 1 / `samples`
/// (`packAccumulateUniforms`).
pub fn pack_accumulate(samples: u32) -> [u8; ACCUMULATE_UNIFORM_SIZE] {
    let mut bytes = [0; ACCUMULATE_UNIFORM_SIZE];
    Floats(&mut bytes).f(0, 1.0 / samples.max(1) as f32);
    bytes
}

/// The bloom chain's sizes below a `width`×`height` source (`mipSizes`).
pub fn bloom_sizes(width: u32, height: u32) -> [[u32; 2]; BLOOM_LEVELS] {
    let mut sizes = [[0; 2]; BLOOM_LEVELS];
    let (mut w, mut h) = (width, height);
    for size in &mut sizes {
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        *size = [w, h];
    }
    sizes
}

/// A downsample's uniforms: the source texel, the threshold, and whether
/// to apply it (the first level only) (`packBloomDownsampleUniforms`).
pub fn pack_bloom_down(source: [u32; 2], threshold: f32, first: bool) -> [u8; BLOOM_UNIFORM_SIZE] {
    let mut bytes = [0; BLOOM_UNIFORM_SIZE];
    let mut f = Floats(&mut bytes);
    f.f(0, 1.0 / source[0] as f32);
    f.f(1, 1.0 / source[1] as f32);
    f.f(2, threshold);
    f.i(3, first.into());
    bytes
}

/// An upsample's uniforms: the source texel and the radius
/// (`packBloomUpsampleUniforms`).
pub fn pack_bloom_up(source: [u32; 2], radius: f32) -> [u8; BLOOM_UNIFORM_SIZE] {
    let mut bytes = [0; BLOOM_UNIFORM_SIZE];
    let mut f = Floats(&mut bytes);
    f.f(0, 1.0 / source[0] as f32);
    f.f(1, 1.0 / source[1] as f32);
    f.f(2, radius);
    bytes
}

/// The capture remap that reads the whole source (upstream's screen pass).
pub const IDENTITY_CAPTURE: [f32; 4] = [1.0, 1.0, 0.0, 0.0];

/// Frame assembly's uniforms with no overlays (`packFrameAssemblyUniforms`
/// with `NO_OVERLAYS`), reading the source through `capture` (uv scale and
/// offset). `bloomed`: a bloom texture is bound. `direct`: the
/// source is the render target itself, not the accumulator (one sample),
/// which the shader reads flipped.
pub fn pack_frame_assembly(
    view: &View,
    look: &Look,
    bloomed: bool,
    direct: bool,
    capture: [f32; 4],
    output_height: u32,
) -> [u8; FRAME_ASSEMBLY_UNIFORM_SIZE] {
    let mut bytes = [0; FRAME_ASSEMBLY_UNIFORM_SIZE];
    let mut f = Floats(&mut bytes);
    view.write(&mut f);
    let bloom_on = look.bloom && look.bloom_intensity > 0.0 && bloomed;
    f.f(8, if bloom_on { look.bloom_intensity } else { 0.0 });
    f.f(9, look.brightness);
    f.f(10, look.tonemap_softness.max(0.0));
    f.f(19, if direct { 1.0 } else { 0.0 });
    // The capture remap (uv scale, offset): upstream's identity, or ours,
    // the inner part of a picture drawn with a margin.
    for (i, v) in capture.iter().enumerate() {
        f.f(24 + i, *v);
    }
    // Ours: the membranes look, its taps a few pixels apart (2.5 at 540
    // tall, as the look was chosen), in the source's uv.
    if look.membranes {
        let px = 2.5 * f64::from(output_height) / 540.0;
        f.f(32, 1.0);
        f.f(33, (px / f64::from(view.window[0].max(1))) as f32);
        f.f(34, (px / f64::from(view.window[1].max(1))) as f32);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floats(bytes: &[u8]) -> Vec<f32> {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect()
    }

    /// The view chain of `common.wgsl` (`world_to_screen_ndc`), in f64.
    fn world_to_screen_ndc(view: &View, p: [f64; 2]) -> [f64; 2] {
        let e = crate::sizing::world_half_extent(view.canvas);
        let ca = f64::from(view.canvas[0]) / f64::from(view.canvas[1]);
        let wa = f64::from(view.window[0]) / f64::from(view.window[1]);
        let lb = if wa > ca {
            [ca / wa, 1.0]
        } else {
            [1.0, wa / ca]
        };
        let z = f64::from(view.zoom);
        [
            (p[0] - f64::from(view.pan[0])) / e[0] * z * lb[0],
            (p[1] - f64::from(view.pan[1])) / e[1] * z * lb[1],
        ]
    }

    /// A view with a margin puts every world point on the same pixel, the
    /// margin further in, whichever way the window's aspect falls.
    #[test]
    fn a_margin_keeps_the_picture() {
        let pixel = |v: &View, p: [f64; 2]| {
            let n = world_to_screen_ndc(v, p);
            [
                (n[0] * 0.5 + 0.5) * f64::from(v.window[0]),
                (0.5 - n[1] * 0.5) * f64::from(v.window[1]),
            ]
        };
        for (canvas, window, centre, half) in [
            ([960, 540], [1920, 1080], [0.0, 0.0], [1.33, 0.75]),
            ([1920, 540], [1280, 720], [-0.9, 0.0], [0.44, 0.25]),
            ([1080, 1920], [1080, 1920], [0.0, 0.0], [0.75, 1.33]),
            ([2000, 600], [600, 600], [0.5, 0.1], [0.3, 0.3]),
        ] {
            let v = View::of_rect(canvas, window, centre, half);
            let m = 64;
            let wide = v.with_margin(m);
            assert_eq!(wide.window, [window[0] + 128, window[1] + 128]);
            for p in [[0.0, 0.0], [0.3, -0.2], [-0.7, 0.4], [1.0, 0.6]] {
                let (a, b) = (pixel(&v, p), pixel(&wide, p));
                assert!(
                    (b[0] - f64::from(m) - a[0]).abs() < 0.05
                        && (b[1] - f64::from(m) - a[1]).abs() < 0.05,
                    "{canvas:?} {window:?} {p:?}: {a:?} vs {b:?}"
                );
            }
        }
    }

    #[test]
    fn the_chain_matches_the_python() {
        let cases = crate::fixture::parity()["coords"]["worldToScreenNdc"]
            .as_array()
            .unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let get = |k: &str| {
                case[k]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x.as_f64().unwrap())
                    .collect::<Vec<_>>()
            };
            let canvas = get("canvasSize");
            let window = get("windowSize");
            let pan = get("pan");
            let p = get("p");
            let view = View {
                canvas: [canvas[0] as u32, canvas[1] as u32],
                window: [window[0] as u32, window[1] as u32],
                pan: [pan[0] as f32, pan[1] as f32],
                zoom: case["zoom"].as_f64().unwrap() as f32,
                shift: [0.0; 2],
            };
            let out = world_to_screen_ndc(&view, [p[0], p[1]]);
            let want = get("out");
            for k in 0..2 {
                assert!((out[k] - want[k]).abs() < 1e-5, "{case}: {out:?}");
            }
        }
    }

    /// A screen's rectangle of the desk fills its window exactly.
    #[test]
    fn of_rect_fills_the_window() {
        // A 2:1 canvas; the world is ±√2 × ±1/√2.
        let canvas = [1448, 724];
        let e = crate::sizing::world_half_extent(canvas);
        // The left half of the world (square), the top-right quarter
        // (2:1), and a tall strip.
        let rects = [
            ([-e[0] / 2.0, 0.0], [e[0] / 2.0, e[1]], [724, 724]),
            (
                [e[0] / 2.0, e[1] / 2.0],
                [e[0] / 2.0, e[1] / 2.0],
                [724, 362],
            ),
            ([0.1, 0.0], [e[0] / 8.0, e[1]], [181, 724]),
        ];
        for (c, h, window) in rects {
            let view = View::of_rect(
                canvas,
                window,
                [c[0] as f32, c[1] as f32],
                [h[0] as f32, h[1] as f32],
            );
            for (corner, ndc) in [([-1.0, -1.0], [-1.0, -1.0]), ([1.0, 1.0], [1.0, 1.0])] {
                let p = [c[0] + corner[0] * h[0], c[1] + corner[1] * h[1]];
                let out = world_to_screen_ndc(&view, p);
                for k in 0..2 {
                    assert!((out[k] - ndc[k]).abs() < 1e-5, "{window:?}: {out:?}");
                }
            }
        }
    }

    #[test]
    fn layouts() {
        let view = View {
            canvas: [1024, 512],
            window: [800, 600],
            pan: [0.25, -0.5],
            zoom: 2.0,
            shift: [0.0; 2],
        };
        let head = [1024.0, 512.0, 800.0, 600.0, 0.25, -0.5, 2.0, 0.0];
        assert_eq!(floats(&pack_camera_view(&view))[..8], head);
        let shifted = View {
            shift: [0.5, -0.25],
            ..view
        };
        assert_eq!(floats(&pack_camera_view(&shifted))[8..10], [0.5, -0.25]);

        let mut config =
            crate::preset::parse(include_str!("../fixtures/Starcrossed.json"), "Starcrossed")
                .unwrap()
                .configs[0]
                .clone();
        config.color_by_cohort = true;
        config.color_sensitivity = 0.25;
        config.color_offset = 0.5;
        let b = pack_cam_brush(&view, &config, &[], None, 0.0);
        let sb = pack_cam_brush(&shifted, &config, &[], None, 0.0);
        assert_eq!(floats(&sb)[10..12], [0.5, -0.25]);
        assert_eq!(floats(&b)[10..12], [0.0, 0.0]);
        assert_eq!(b.len(), CAM_BRUSH_UNIFORM_SIZE);
        assert_eq!(b[56..60], 0i32.to_le_bytes(), "no palette: the wheel");
        let palette = crate::palette::Palette::random(3);
        let p = pack_cam_brush(&view, &config, &[], Some(&palette), 0.0);
        assert_eq!(p[56..60], (palette.stops.len() as i32).to_le_bytes());
        let pf = floats(&p);
        assert_eq!(pf[15], palette.edge);
        let s = palette.stops[1];
        assert_eq!(
            pf[176 + 4..176 + 8],
            [s.color[0], s.color[1], s.color[2], s.at]
        );
        assert_eq!(p[..56], b[..56]);
        assert_eq!(floats(&b)[MERGE_AT..MERGE_AT + 2], [0.0, 0.0], "merge off");
        let mut merged = b.clone();
        set_colour_merge(&mut merged, 0.8);
        assert_eq!(floats(&merged)[MERGE_AT..MERGE_AT + 2], [1.0, 0.8]);
        assert_eq!(merged[..MERGE_AT * 4], b[..MERGE_AT * 4]);
        assert_eq!(MERGE_AT * 4 + 16, CAM_BRUSH_UNIFORM_SIZE);
        let f = floats(&b);
        assert_eq!(f[..8], head);
        assert_eq!([f[8], f[9]], [1.5, 0.045]);
        assert_eq!(i32::from_le_bytes(b[48..52].try_into().unwrap()), 1);
        assert_eq!(f[13], -1.0);
        assert_eq!(f[16..20], [0.0, 0.0, 0.25, 0.5]);
        // Several species: each swatch its slot's, the last one's past the end.
        let other = SimulationConfig {
            color_offset: 0.75,
            ..config.clone()
        };
        let m = floats(&pack_cam_brush(
            &view,
            &config,
            &[config.clone(), other],
            None,
            0.1,
        ));
        assert_eq!([m[19], m[23], m[16 + 39 * 4 + 3]], [0.5, 0.75, 0.75]);
        // The hue tilt rides camera.w; off, it is zero (upstream's lane).
        assert_eq!(m[7], 0.1);
        assert_eq!(f[7], 0.0);
        assert_eq!(f[172..176], [0.0, 0.0, 0.25, 0.5], "the last swatch");

        assert_eq!(floats(&pack_accumulate(4))[0], 0.25);
        assert_eq!(
            bloom_sizes(1000, 3),
            [[500, 1], [250, 1], [125, 1], [62, 1], [31, 1]]
        );

        let look = Look::default();
        let a = floats(&pack_frame_assembly(
            &view,
            &look,
            true,
            true,
            IDENTITY_CAPTURE,
            540,
        ));
        assert_eq!(a[..8], head);
        assert_eq!(a[8..12], [0.1, 2.0, 2.5, 0.0]);
        assert_eq!(a[19], 1.0);
        assert_eq!(a[24..28], [1.0, 1.0, 0.0, 0.0]);
        let a = floats(&pack_frame_assembly(
            &view,
            &look,
            false,
            false,
            [0.9, 0.8, 0.05, 0.1],
            540,
        ));
        assert_eq!([a[8], a[19]], [0.0, 0.0]);
        assert_eq!(a[24..28], [0.9, 0.8, 0.05, 0.1]);
        assert_eq!(a[32..36], [0.0; 4], "the glow: no membranes");
        let skins = Look {
            membranes: true,
            ..look
        };
        let a = floats(&pack_frame_assembly(
            &view,
            &skins,
            true,
            false,
            IDENTITY_CAPTURE,
            540,
        ));
        // 2.5 px at 540 tall, in the 800x600 source's uv.
        assert_eq!(a[32], 1.0);
        assert!((a[33] - 2.5 / 800.0).abs() < 1e-7 && (a[34] - 2.5 / 600.0).abs() < 1e-7);
    }
}
