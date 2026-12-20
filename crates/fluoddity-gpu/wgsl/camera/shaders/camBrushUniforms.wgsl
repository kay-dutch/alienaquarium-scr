// fluoddity-scr: `CamBrushUniforms`, moved here out of camBrush.wgsl (MIT,
// Copyright (c) 2026 Jesse Gelders) so that our colour field's compute pass
// reads the same uniforms; and the colour field's grid. The includer
// declares `u : CamBrushUniforms`.

// HOW MANY SLOTS RIDE THE APPEARANCE TABLE. Must equal `SLOT_COUNT` in
// `sand/palette.ts`, which is the length of the ConfigData array and therefore
// the range a particle's config_index can take; `shaders.test.ts` asserts they
// agree. A mismatch would colour the materials above the cut from whatever
// followed the array in memory.
const SWATCH_COLOR_COUNT: i32 = 40;

// THE THREE COLOUR MODES. Mirrored from `sand/colorMode.ts`, whose
// `colorModeIndex` produces exactly these; shaders.test.ts pins the pair.
//
// Zero is BEHAVIOR so that a uniform which failed to be written (all zeroes)
// renders the original look rather than an unrecognised mode.
const MODE_BEHAVIOR: i32 = 0;
const MODE_COHORT: i32   = 1;
const MODE_SWATCH: i32   = 2;

// How far apart consecutive cohorts land on the hue wheel. Three quarters of a
// turn separates neighbours without the arbitrary jumble a hash gives, and hue
// is periodic so it wraps on its own -- no normalizing by the cohort count.
const COHORT_COLOR_CONSTANT: f32 = 0.75;

struct CamBrushUniforms {
    canvas_res : vec4f,   // xy: canvas size   zw: window size
    camera     : vec4f,   // xy: pan   z: zoom   w: fluoddity-scr: hue tilt (turns)
    // x: sprite_size   y: particle_alpha
    // zw: fluoddity-scr: the framing shift (world units), 0 = none
    //
    // `z` HELD ONE COLOUR SENSITIVITY FOR THE WHOLE FRAME, taken from the
    // master slot. It is unwritten now that every slot carries its own -- see
    // the table below. Left empty rather than reused so a stale read is a
    // visible zero rather than a plausible wrong number.
    sprite     : vec4f,
    // x: color_mode(i)   y: highlighted cohort (< 0 = none)
    // z: fluoddity-scr: palette stops in use(i), 0 = the HSV wheel
    // w: fluoddity-scr: half the palette's blend width, in turns
    flags      : vec4f,
    // ONE SLOT'S WHOLE APPEARANCE PER ENTRY, indexed by config_index:
    //
    //   xy  hue and saturation, the authored swatch colour (Swatch mode)
    //   z   color_sensitivity, the coefficient A  (the two signal modes)
    //   w   color_offset, the bias B              (the two signal modes)
    //
    // A vec4f array rather than a vec2f one because a uniform array's elements
    // are padded to 16 bytes each in the std140-style layout WGSL uses for the
    // `uniform` address space -- declaring it as vec2f would reserve the same
    // memory while making the stride a lie. Saying vec4f kept the shape honest,
    // and left exactly the room the two coefficients needed when appearance
    // became per-config: all four lanes are data now.
    swatches   : array<vec4f, 40>,
    // fluoddity-scr: the palette the signal modes read hue through instead of
    // the HSV wheel: `palette_count()` stops, rgb in xyz, in w where each
    // one's share of the hue circle starts (ascending), blended into each
    // other at the boundaries (see `palette_color`).
    palette    : array<vec4f, 16>,
    // fluoddity-scr: the colour merge (`colourField.wgsl`). x: on (1) or
    // off (0)   y: strength 0..1   zw: unused
    merge      : vec4f,
}

// fluoddity-scr: THE COLOUR FIELD. A coarse grid over the world, one cell per
// `FIELD_CELL` canvas texels, each three i32 (fixed point, `FIELD_SCALE`):
// the sum of cos and sin of the hue (`signal_hue`) of the live particles in it,
// and their count. `colourField.wgsl` fills it each frame; the particle view
// reads it, bilinearly, for the circular mean of the colours around a
// particle.
const FIELD_CELL: f32 = 8.0;
const FIELD_SCALE: f32 = 256.0;

fn merge_on() -> bool { return u.merge.x > 0.5; }

fn color_mode() -> i32 { return bitcast<i32>(u.flags.x); }

// A particle's hue in the two signal modes, before the tilt: `hue = A *
// signal + B` with its slot's coefficients (camBrush.wgsl's fragment stage
// explains them); the signal its rule's output, or its cohort's place.
fn signal_hue(col_params: vec2f, config_index: i32) -> f32 {
    let ab = u.swatches[clamp(config_index, 0, SWATCH_COLOR_COUNT - 1)].zw;
    let signal = select(col_params.x,
                        col_params.y * COHORT_COLOR_CONSTANT,
                        color_mode() == MODE_COHORT);
    return ab.x * signal + ab.y;
}

fn field_dims() -> vec2i {
    return vec2i(ceil(u.canvas_res.xy / FIELD_CELL));
}

// A world position in cells (continuous: cell i spans i..i+1).
fn field_coord(p: vec2f) -> vec2f {
    let e = world_half_extent_from_res(u.canvas_res.xy);
    return (p / e * 0.5 + 0.5) * vec2f(field_dims());
}

// The first of a cell's three values, clamped into the grid.
fn field_index(c: vec2i) -> u32 {
    let d = field_dims();
    let k = clamp(c, vec2i(0), d - vec2i(1));
    return u32(k.y * d.x + k.x) * 3u;
}
