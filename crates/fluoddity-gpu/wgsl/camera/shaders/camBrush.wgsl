// fluoddity-scr: Fluoddity-Web 54ae1f4, src/camera/shaders/camBrush.wgsl (MIT, Copyright (c) 2026 Jesse Gelders). Changed where marked `fluoddity-scr:` (palettes, framing, hue tilt).
// Particle-cam: one instanced quad per entity, drawn straight to the screen.
// A port of `camera/shaders/cam_brush.vert` + `cam_brush.frag`, joined into one
// module because a WebGPU pipeline takes both stages from one place.
//
// Unlike the old brush pass (which splatted into the canvas in canvas-ndc),
// this goes all the way to SCREEN ndc, so the camera transform is baked into
// the vertices here. The present pass must therefore NOT apply the camera again.
//
// Colour is decided HERE and nowhere upstream. `entityUpdate` transmits BOTH
// signals and chooses neither: `col_params.x` is a raw output of the black box
// the particle evaluates each step, `col_params.y` is its cohort index.
//
// THAT SPLIT IS THE POINT. Colour is a display decision, so deciding it in the
// compute shader would mean a checkbox that does nothing until the next physics
// step -- appearing broken exactly while paused, which is when you most want to
// flip between the two and compare. Here, both toggles are immediate.
#include "common.wgsl"

// fluoddity-scr: `SWATCH_COLOR_COUNT` is in camBrushUniforms.wgsl now.

// fluoddity-scr: the colour modes are in camBrushUniforms.wgsl now.

#include "camBrushUniforms.wgsl"

@group(0) @binding(0) var<uniform> u : CamBrushUniforms;
// READ-ONLY, in the VERTEX STAGE. A vertex stage cannot write storage at all,
// so `read` is not a choice here.
@group(0) @binding(1) var<storage, read> entities : array<Entity>;
// fluoddity-scr: the colour field (`colourField.wgsl`), read in the vertex
// stage only when the merge is on.
@group(0) @binding(2) var<storage, read> field : array<i32>;


// One slot's appearance entry, clamped into the table.
//
// CLAMPED RATHER THAN TRUSTED: `config_index` is bounds-checked everywhere it
// is read in the physics (`entityUpdate.wgsl` clamps it too), and an index past
// the table here would be an out-of-bounds uniform read. The dead-particle test
// in the vertex stage means this is never reached with a negative index, but
// the clamp costs nothing and makes the read safe on its own terms.
//
// THE ONE PLACE THAT INDEXES THE TABLE, so the clamp is written once and the
// two readers below cannot disagree about which slot they are describing.
fn swatch_entry(index: i32) -> vec4f {
    return u.swatches[clamp(index, 0, SWATCH_COLOR_COUNT - 1)];
}

// A swatch's authored hue and saturation. Swatch mode's colour.
fn swatch_color(index: i32) -> vec2f {
    return swatch_entry(index).xy;
}

// THIS SLOT'S HUE COEFFICIENTS: x is sensitivity (A), y is offset (B), for
// `hue = A * signal + B`.
//
// PER-SLOT, WHICH IS THE POINT. The camera used to take one sensitivity for the
// whole frame from the master slot, so every material on screen answered to the
// master's slider and each other slot's copy was saved and silently ignored.
// Read by the particle's own config_index, a material's colour settings now
// describe that material.
fn hue_coefficients(index: i32) -> vec2f {
    return swatch_entry(index).zw;
}

// The cohort the mouse is resting on, or negative when none is. A PLAIN FLOAT
// AND NOT A SEPARATE BOOLEAN LANE: cohorts are non-negative (`get_cohort` is a
// non-negative ramp), so "no highlight" has a spare value of its own and a
// second lane could only ever disagree with this one.
fn highlighted_cohort() -> f32 { return u.flags.y; }

// fluoddity-scr: `COHORT_COLOR_CONSTANT` is in camBrushUniforms.wgsl now.

// THE TWO HIGHLIGHT KNOBS. Both describe what a particle OUTSIDE the
// highlighted cohort KEEPS, so both run 0..1 and 1.0 is "no effect" -- setting
// both to 1.0 disables the visual highlight without disabling the two-stage
// selection that depends on it.
//
// Tweak these; do not tweak the arithmetic at the bottom of the fragment stage.
const COHORT_DIM: f32 = 0.125;    // ...of its brightness
const COHORT_WASH: f32 = 0.25;    // ...of its saturation

struct VsOut {
    @builtin(position) clip : vec4f,
    @location(0) uv : vec2f,
    @location(1) pos_vel : vec4f,
    // `flat` because every vertex of a sprite reads the same entity, so the
    // value is constant across the quad -- interpolating it would be four
    // identical corners' worth of arithmetic for the same answer. Dropping the
    // attribute does not error: the hue would simply interpolate across each
    // sprite, which reads as a rendering style rather than as a bug.
    @location(2) @interpolate(flat) col_params : vec2f,
    // WHICH SWATCH PAINTED THIS PARTICLE, for Color By Swatch.
    //
    // `flat` and an i32 for the same reason as above and one more: a config
    // index is an identity, not a quantity, so interpolating it across the quad
    // would produce indices that belong to no material at all. It is carried
    // rather than re-read in the fragment stage because the entity buffer is
    // bound to the VERTEX stage only -- see the binding's note.
    @location(3) @interpolate(flat) config_index : i32,
    // fluoddity-scr: the particle's hue in the signal modes (before the
    // tilt), moved toward its neighbourhood's by the colour merge.
    @location(4) @interpolate(flat) hue : f32,
}

// Rotate a local offset into the entity's velocity frame, so the sprite is
// oriented along travel. Falls back to axis-aligned when nearly stationary.
//
// An `if`, NOT `select()`. `select` evaluates both arms, and the discarded arm
// here is `normalize(vec2f(0.0))` -- a divide by zero. The same decision
// recorded in web/README.md for the engine's singularity guards.
fn to_velocity_frame(offset: vec2f, vel: vec2f) -> vec2f {
    if (dot(vel, vel) == 0.0) { return offset; }
    let forward = normalize(vel);
    let left = vec2f(-forward.y, forward.x);
    return forward * offset.x + left * offset.y;
}

@vertex
fn vs_main(@builtin(vertex_index) vertex_id : u32,
           @builtin(instance_index) instance_id : u32) -> VsOut {
    let e = entities[instance_id];

    // DEAD PARTICLES ARE NOT DRAWN, culled in the vertex stage so that at a
    // mostly-empty sand world, where dead particles are nearly the whole draw,
    // no fragment cost is paid. A w of 0 empties the clip volume, so nothing is
    // rasterized.
    if (e_is_dead(e)) {
        var dead : VsOut;
        dead.clip = vec4f(0.0, 0.0, 0.0, 0.0);
        dead.uv = vec2f(0.0);
        dead.pos_vel = vec4f(0.0);
        dead.col_params = vec2f(0.0);
        // ZERO, not the entity's own index -- a dead particle's is negative
        // (that IS the death flag), and nothing downstream should see one.
        // Nothing is rasterized from this vertex anyway; this keeps the struct
        // fully written rather than leaving one field to whatever was there.
        dead.config_index = 0;
        dead.hue = 0.0;
        return dead;
    }

    // fluoddity-scr: framing. The world is drawn shifted by `sprite.zw` and
    // wrapped round, which on a torus moves only where things sit on screen
    // (the rule of thirds; `framing.rs`). The host leaves it zero unless the
    // world wraps.
    var entity_pos = e_pos(e);
    if (any(u.sprite.zw != vec2f(0.0))) {
        entity_pos = world_wrap(entity_pos + u.sprite.zw, u.canvas_res.xy);
    }
    let entity_vel = e_vel(e);
    let size = e_size(e) * u.sprite.x;

    // STRIP ORDER -- (-,-) (+,-) (-,+) (+,+) -- not the fan order of
    // cam_brush.vert:46-54. TRIANGLE_FAN is not a WebGPU topology, and a strip
    // over the fan's vertex order draws a bowtie.
    //
    // The uv and the offset are ONE value (strip_corner, common.wgsl), so they
    // cannot be permuted apart. That matters more than it looks: the fragment
    // kernel below is `gaussian(uv - 0.5)` gated by `length(uv - 0.5) > 0.5`,
    // which is RADIALLY SYMMETRIC about the quad's centre -- so a mismatched
    // pairing would render a pixel-identical sprite and could not be caught by
    // looking at it. Computed, not looked up: see strip_corner for why.
    let corner = strip_corner(vertex_id);
    let offset = (corner * 2.0 - 1.0) * size;

    // The offset is added in WORLD space, before the transform, which is what
    // makes particles world-sized: they grow as you zoom in, exactly as if you
    // were moving closer to a physical object.
    let vertex_pos = entity_pos + to_velocity_frame(offset, entity_vel);

    // ========================================================================
    // NO Y FLIP HERE -- and note that the old brush pass, which this file
    // otherwise mirrored, DID negate y. The difference is the TARGET, not the
    // shader.
    //
    //   brush pass    rasterized into the CANVAS TEXTURE, which is read back
    //                 through world_to_uv (y-up). WebGPU's top-left framebuffer
    //                 origin means an unflipped y-up NDC deposits into the
    //                 mirrored row from the one the sensor reads -- a feedback
    //                 loop reading its own mirror. Hence the negation there.
    //                 (The splat is now an atomic deposit that indexes the
    //                 canvas by texture row, with no rasterizer and no flip.)
    //
    //   camBrush.wgsl rasterizes into the HDR SCREEN target, which is consumed
    //                 by accumulate -> frameAssembly -> swap chain, all
    //                 unflipped fullscreen passes. Its only correctness partner
    //                 is camera.wgsl (TRAIL), which walks this same transform
    //                 BACKWARDS from an unflipped quad. The two modes agree
    //                 exactly when neither flips.
    //
    // THAT AGREEMENT IS THE TEST. camera.py:14-18 -- toggling between TRAIL and
    // PARTICLES must not shift the image. If this file gained a flip, PARTICLES
    // would be vertically mirrored relative to TRAIL, which IS visible: switch
    // ?camera=trail to ?camera=particles and watch whether the structure jumps.
    // ========================================================================
    var out : VsOut;
    out.clip = vec4f(
        world_to_screen_ndc(vertex_pos, u.canvas_res.xy, u.canvas_res.zw,
                            u.camera.xy, u.camera.z),
        0.0, 1.0);
    out.uv = corner;
    out.pos_vel = vec4f(entity_pos, entity_vel);
    out.col_params = e_col_params(e);
    out.config_index = e_config_index(e);
    out.hue = merged_hue(e_pos(e), signal_hue(out.col_params, out.config_index));
    return out;
}

// fluoddity-scr: THE COLOUR MERGE. `own` (the particle's hue, turns) moved
// toward the circular mean of the hues around `p` in the colour field,
// bilinearly between the four nearest cells. A body whose particles' hues
// spread round the wheel adds up to grey on screen; moved toward their mean
// it takes one colour, its variety kept in what is left of each own hue.
// Not in haze (few particles), nor where the hues cancel out (no mean).
fn merged_hue(p: vec2f, own: f32) -> f32 {
    if (!merge_on() || color_mode() == MODE_SWATCH) { return own; }
    let c = field_coord(p) - 0.5;
    let i = vec2i(floor(c));
    let f = c - floor(c);
    var sum = vec3f(0.0);
    for (var k = 0; k < 4; k++) {
        let o = vec2i(k & 1, k >> 1);
        let w = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        let at = field_index(i + o);
        sum += w * vec3f(f32(field[at]), f32(field[at + 1u]), f32(field[at + 2u]) * FIELD_SCALE);
    }
    if (sum.z <= 0.0) { return own; }
    let agree = length(sum.xy) / sum.z;            // 0 cancelled .. 1 one hue
    let count = sum.z / FIELD_SCALE;               // particles, bilinearly
    let w = u.merge.y * smoothstep(0.08, 0.25, agree) * smoothstep(4.0, 16.0, count);
    let mean = atan2(sum.y, sum.x) / 6.2831853;
    let d = mean - own;
    return own + w * (d - round(d));
}

// Duplicated from camera.wgsl deliberately -- the GLSL duplicates it too
// (`camera.frag:26`, `cam_brush.frag:37`) and it is NOT in common.glsl, so
// hoisting it would make common.wgsl diverge from the file it mirrors.
// fluoddity-scr: palettes. The number of stops in use; 0 keeps the HSV wheel.
fn palette_count() -> i32 { return clamp(bitcast<i32>(u.flags.z), 0, 16); }

// fluoddity-scr: a hue (periodic, like the wheel's) as a colour of the
// palette: the stop whose share of the circle holds it, pure over the middle
// of its share and blending smoothly into its neighbours within `flags.w` of
// either boundary, so a creature's gradients stay smooth whatever order the
// colours come in, and the blends (which pass near grey between distant
// hues) stay short. Mirrors `Palette::color` in fluoddity-core.
fn palette_color(hue: f32) -> vec3f {
    let n = palette_count();
    let x = fract(hue);
    var i = n - 1;
    for (var k = 0; k < n; k++) {
        if (u.palette[k].w <= x) { i = k; }
    }
    let prev = (i + n - 1) % n;
    let next = (i + 1) % n;
    let start = u.palette[i].w;
    var end = u.palette[next].w;
    var y = x;
    if (y < start) { y += 1.0; }
    if (end <= start) { end += 1.0; }
    let e = max(u.flags.w, 1e-4);
    var c = mix(u.palette[prev].xyz, u.palette[i].xyz, smoothstep(start - e, start + e, y));
    c = mix(c, u.palette[next].xyz, smoothstep(end - e, end + e, y));
    return c;
}

fn hsv2rgb(c: vec3f) -> vec3f {
    let K = vec4f(1.0, 2.0 / 3.0, 1.0 / 3.0, 3.0);
    let p = abs(fract(c.xxx + K.xyz) * 6.0 - K.www);
    return c.z * mix(K.xxx, clamp(p - K.xxx, vec3f(0.0), vec3f(1.0)), c.y);
}

fn gaussian(pos: vec2f, sigma: f32) -> f32 {
    let sigma2 = sigma * sigma;
    let norm = 1.0 / (2.0 * 3.14159265359 * sigma2);
    return norm * exp(-dot(pos, pos) / (2.0 * sigma2));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let centered = in.uv - 0.5;
    if (length(centered) > 0.5) { discard; }   // circular sprite, not a square

    let kernel = gaussian(centered, 0.163);

    // THE THREE COLOUR MODES. Exactly one applies -- see `sand/colorMode.ts` on
    // why this is an enumerated mode rather than two independent toggles.
    //
    // Hue is periodic, so no clamping or wrapping is needed anywhere here -- a
    // large signal simply travels further around the wheel, and a bias past the
    // end of the wheel arrives back at the start.
    //
    // ## THE TWO SIGNAL MODES ARE `hue = A * signal + B`
    //
    // A is Color Sensitivity, B is Color Offset, and BOTH COME FROM THE SLOT
    // THE PARTICLE WAS PAINTED FROM -- see `hue_coefficients`. They differ only
    // in which signal they multiply:
    //
    //   BEHAVIOR  the brain's own output, whose scale is arbitrary, so A is
    //             what makes it legible as hue at all.
    //   COHORT    the cohort index times a fixed spacing, so A sets how far
    //             apart the populations sit on the wheel.
    //
    // WHAT B BUYS: without it every material starts at hue 0 and fans out from
    // red, so two configs with similar signals are indistinguishable and a
    // palette cannot be composed. The bias moves a population to its own corner
    // of the wheel and lets A read as variation WITHIN that colour. A alone
    // could never do this -- it scales the signal, so at any gain the hue still
    // passes through 0 wherever the signal does.
    //
    // A RUNS -1..1 and B RUNS 0..1 (see settingsSpec.ts). A is signed because
    // reversing which way a signal pushes the hue is meaningful; B spans the
    // wheel exactly once, and since hue is periodic that is every colour there
    // is -- a signed range would only offer each one twice.
    //
    // SWATCH MODE USES NEITHER, and that is not an oversight. The other two
    // derive a hue from a number whose scale is arbitrary; a swatch colour was
    // CHOSEN. Applying a gain would rotate every material away from the colour
    // its author picked, and a bias would do it twice over -- the picker
    // already puts the hue exactly where the author wants it. It is also the
    // only mode that carries its own saturation, which is the whole reason it
    // exists -- the other two pin it at 0.8.
    var hue : f32;
    var saturation = 0.8;
    let mode = color_mode();
    if (mode == MODE_SWATCH) {
        let picked = swatch_color(in.config_index);
        hue = picked.x;
        saturation = picked.y;
    } else {
        // fluoddity-scr: `hue = A * signal + B` (`signal_hue`, one lookup
        // for both signal modes, the same expression over two signals) as
        // the vertex stage reckoned it, moved by the colour merge.
        hue = in.hue;
        // fluoddity-scr: the hue tilt. Colours drift gently across the desk
        // from top left to bottom right, so bands of one colour lie along
        // the rising diagonal (bottom left to top right). From where the
        // particle is drawn (after the framing's shift), over the whole
        // world: up to `camera.w` turns either way at the corners.
        let e = world_half_extent_from_res(u.canvas_res.xy);
        let p = in.pos_vel.xy;
        hue += u.camera.w * 0.5 * (p.x / e.x - p.y / e.y);
    }

    // THE COHORT HIGHLIGHT. `col_params.y` is floor(cohort)
    // (entityUpdate.wgsl:531) and the highlighted cohort arrives already
    // floored by entityPick.wgsl's derive pass, so both sides of this
    // comparison are integers-in-a-float and `==` is exact. Comparing a floored
    // value against a raw one would match nothing and dim the entire field.
    //
    // INDEPENDENT OF THE COLOUR MODE. The highlight answers "which particles am
    // I about to select", the mode answers "how is hue assigned" -- a user
    // colouring by the black-box signal, or by swatch, still needs to see what a
    // click will take. Applied to the returned COLOUR rather than to alpha, so
    // it dims what the particle contributes without changing the additive
    // blend's shape.
    // TWO KNOBS, BOTH APPLIED TO THE SAME PARTICLES. Brightness alone reads as
    // "further away"; pulling the colour toward grey as well reads as "not the
    // thing you are looking at", which is what the highlight actually means. The
    // saturation is the one below, so the wash multiplies it rather than
    // replacing it -- COHORT_WASH of 1.0 leaves the hue exactly as it was and
    // turns this half off, the same way COHORT_DIM of 1.0 turns the other half
    // off.
    var dim = 1.0;
    var wash = 1.0;
    if (highlighted_cohort() >= 0.0 && in.col_params.y != highlighted_cohort()) {
        dim = COHORT_DIM;
        wash = COHORT_WASH;
    }

    // `saturation` rather than a literal 0.8: the two signal modes set it to
    // exactly that above, so their output is unchanged, while Swatch mode
    // carries the saturation its author picked. The wash still multiplies it,
    // so a desaturated swatch washes further toward grey when it is outside the
    // highlighted cohort -- which is the highlight doing its job in every mode.
    var rgb = hsv2rgb(vec3f(hue, saturation * wash, 1.0));
    // fluoddity-scr: the signal modes through the palette, when one is set.
    if (palette_count() > 0 && mode != MODE_SWATCH) {
        rgb = mix(vec3f(1.0), palette_color(hue), wash);
    }
    return vec4f(rgb * kernel * u.sprite.y * dim, 1.0);
}
