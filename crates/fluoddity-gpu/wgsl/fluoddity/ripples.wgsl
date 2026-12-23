// fluoddity-scr (ours, not Fluoddity-Web's): rings on the water between
// worlds (the owner: "this water-like surface will get bubble rings and
// those rings will wash away old world with the new one"). Drops fall on the
// old world's last frame (the sheet, fading to black); each sends out a
// train of rings. Both worlds are seen through the moving water: the
// pictures bend along the rings (refraction), arcs facing the light glint in
// the colours they reflect, and trains that cross interfere. Behind a
// train's leading rings the new world (fresh, this frame's) shows instead of
// the old; the water calms as the transition ends, leaving the new world as
// it is.
//
// As in real drop ripples, the leading rings are the shortest and the train
// strongest in its middle, the crests slide back through the train (rigid
// crests read as a stamp, and at speed they strobe), the light is added in
// linear light with a screen blend, only on arcs facing it, tinted by the
// scene (an even sheen read as neon on black).
//
// In pixels (y down). Each drop: its centre, the radius of its leading ring
// (0 or less: not fallen yet) and its strength; the CPU grows the radii so
// the trains have passed every pixel before the end.

struct Ripples {
    // xy: the target's size in pixels   z: drops in use   w: the water's calm (1 still)
    frame : vec4f,
    // x: wavelength at the leading ring   y: the train's length
    // z: refraction, pixels per unit slope   w: highlight strength
    wave  : vec4f,
    // x: the old world's brightness (it fades to black as it is washed)
    // y: how far a leading ring moves in a frame, pixels
    fade  : vec4f,
    // Each: xy centre, z leading radius, w strength.
    drops : array<vec4f, 8>,
}

@group(0) @binding(0) var<uniform> u : Ripples;
@group(0) @binding(1) var sheet : texture_2d<f32>;
@group(0) @binding(2) var fresh : texture_2d<f32>;
@group(0) @binding(3) var pictures : sampler;

const TAU: f32 = 6.28318531;
// Drop ripples disperse: the leading rings are the shortest, and the
// wavenumber falls by this share across the train (its last rings
// 1 / (1 - CHIRP) times as long).
const CHIRP: f32 = 0.4;
// The crests move at (1 - DRIFT) of the leading ring's speed, sliding back
// through the train as capillary ripples do.
const DRIFT: f32 = 0.35;
// The light: from the upper left.
const LIGHT: vec2f = vec2f(-0.6, -0.8);
// What a glinting arc reflects (linear light): a faint cool sky, so rings
// show over black, and the scene a little way off.
const SKY: vec3f = vec3f(0.75, 0.85, 1.0) * 0.03;
const SCENE: f32 = 0.15;

// A dither of +-0.5/255: faint gradients over black band in 8 bits.
fn dither(p : vec2f) -> f32 {
    return (fract(52.9829189 * fract(dot(p, vec2f(0.06711056, 0.00583715)))) - 0.5) / 255.0;
}

@vertex
fn vs_main(@builtin(vertex_index) vi : u32) -> @builtin(position) vec4f {
    // Strip order: (-,-) (+,-) (-,+) (+,+).
    let corner = vec2f(f32(vi & 1u), f32(vi >> 1u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position : vec4f) -> @location(0) vec4f {
    let p = position.xy;
    let lambda = u.wave.x;
    let train = u.wave.y;
    let live = 1.0 - u.frame.w;
    // The water's slope (the gradient of its height) and how far the new
    // world has come in.
    var slope = vec2f(0.0);
    var washed = 0.0;
    let n = u32(u.frame.z);
    for (var i = 0u; i < n; i++) {
        let drop = u.drops[i];
        if (drop.z <= 0.0) {
            continue;
        }
        let d = p - drop.xy;
        let dist = max(length(d), 1e-3);
        // Behind the leading ring, 0 at it, 1 at the train's end.
        let behind = (drop.z - dist) / train;
        // The new world shows from a third of the way into the train.
        washed = max(washed, smoothstep(0.15, 0.45, behind));
        if (behind < -0.05 || behind > 1.0) {
            continue;
        }
        // The train's envelope: rising over its first third, strongest in
        // its middle (where the old world gives way: the bending hides the
        // seam), falling to a calm centre; a wider ring is a weaker one (its
        // energy spread round a longer circle).
        let b = clamp(behind, 0.0, 1.0);
        let envelope = smoothstep(-0.05, 0.3, behind) * (1.0 - smoothstep(0.6, 1.0, behind));
        let spread = inverseSqrt(1.0 + drop.z / (20.0 * lambda));
        // The phase: the wavenumber falling linearly across the train,
        // integrated (so `local` is each ring's true wavelength), the crests
        // drifting back.
        let s = drop.z - dist;
        let local = lambda / (1.0 - CHIRP * b);
        let phase = (s / lambda) * (1.0 - 0.5 * CHIRP * b) - DRIFT * drop.z / lambda;
        // Rings too fine for the pixels, or moving too far a frame for the
        // eye to follow, fade (their bending stays in the envelope's).
        let crawl = u.fade.y * (1.0 / local - DRIFT / lambda);
        let sharp = smoothstep(2.0, 4.0, local) * (1.0 - smoothstep(0.3, 0.5, abs(crawl)));
        // d(height)/d(dist): the slope across the ring.
        let ds = cos(TAU * phase) * envelope * spread * drop.w * sharp;
        slope += (d / dist) * ds;
    }
    // Crossing trains add up: keep the slope where the picture cannot fold.
    slope *= live / max(1.0, length(slope));
    // Both pictures through the water, bent by its slope.
    let size = u.frame.xy;
    let q = clamp(p + slope * u.wave.z, vec2f(0.5), size - 0.5) / size;
    let before = textureSampleLevel(sheet, pictures, q, 0.0).rgb * u.fade.x;
    let after = textureSampleLevel(fresh, pictures, q, 0.0).rgb;
    // In (roughly) linear light from here.
    var c = mix(before * before, after * after, washed);
    // Slopes facing the light are lit a little, the others shaded.
    let lit = dot(slope, LIGHT);
    c *= 1.0 + 0.25 * clamp(lit, -1.0, 1.0);
    // Arcs facing the light glint with what they reflect: the faint sky and
    // the scene a little way off (most pixels skip the fetches).
    let shape = smoothstep(0.25, 0.9, lit);
    var reflected = SKY;
    if (shape > 0.0) {
        let r = clamp(p - slope * u.wave.z, vec2f(0.5), size - 0.5) / size;
        let rb = textureSampleLevel(sheet, pictures, r, 0.0).rgb * u.fade.x;
        let ra = textureSampleLevel(fresh, pictures, r, 0.0).rgb;
        reflected += SCENE * mix(rb * rb, ra * ra, washed);
    }
    // A screen blend: a glint never clips a bright creature to white.
    c += u.wave.w * shape * reflected * (1.0 - c);
    return vec4f(sqrt(c) + live * dither(p), 1.0);
}
