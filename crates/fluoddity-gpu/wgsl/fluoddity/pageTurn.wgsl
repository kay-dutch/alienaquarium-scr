// fluoddity-scr (ours, not Fluoddity-Web's): the page turn between worlds.
// The old world's last frame is a sheet of paper over the new one; its
// corner is lifted and the sheet rolls over a cylinder toward the opposite
// corner, its back (the picture mirrored, dim) lying over what is still
// flat, until it has gone and the new world shows (the owner's picture:
// "somebody picked up the left bottom corner and turned it with the motion
// to the top right corner").
//
// In pixels (y down), along the direction `dir` from the lifted corner
// `origin`: a point of the sheet at distance s from the corner is flat while
// s > L (the fold line). A point with s < L has rolled: an arc of length
// a = L - s round the cylinder of radius R standing on the fold line, angle
// a / R: under the cylinder for the first quarter turn (its front seen),
// over it for the second (its back seen), then the flap, back up, lifted
// off the sheet and so seen foreshortened: at L + FLAP (a - pi R) (the
// owner found the flap lying flat too big: "should be flatter"). Each
// pixel takes the highest layer
// that is part of the sheet; where none is, the new world shows, shaded near
// the fold.

struct PageUniforms {
    // xy: the target's size in pixels   zw: the lifted corner, in pixels
    frame : vec4f,
    // xy: the direction of the turn (unit)   z: the fold line L   w: radius R
    curl  : vec4f,
}

@group(0) @binding(0) var<uniform> u : PageUniforms;
@group(0) @binding(1) var page : texture_2d<f32>;
@group(0) @binding(2) var page_sampler : sampler;

const PI: f32 = 3.14159265;
// The back of the sheet is paper, the picture faintly through it (the owner's
// reference: a classic curl, a light paper back shaded across the curl, a
// soft shadow under it). A soft grey rather than white: it passes over a
// dark screen at night.
const PAPER: vec3f = vec3f(0.74, 0.73, 0.70);
const THROUGH: f32 = 0.12;
// The flap's foreshortening: lifted off the sheet, it shows this share of
// its length (the owner found it lying flat too big: "should be flatter").
const FLAP: f32 = 0.4;
// Conical, not cylindrical: the radius and the flap grow from one end of the
// fold to the other by these shares, so the flap's edge curves.
const CONE_RADIUS: f32 = 0.6;
const CONE_FLAP: f32 = 0.5;

@vertex
fn vs_main(@builtin(vertex_index) vi : u32) -> @builtin(position) vec4f {
    // Strip order: (-,-) (+,-) (-,+) (+,+).
    let corner = vec2f(f32(vi & 1u), f32(vi >> 1u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn on_sheet(q : vec2f) -> bool {
    return all(q >= vec2f(0.0)) && all(q < u.frame.xy);
}

fn sheet(q : vec2f) -> vec3f {
    return textureSampleLevel(page, page_sampler, q / u.frame.xy, 0.0).rgb;
}

@fragment
fn fs_main(@builtin(position) position : vec4f) -> @location(0) vec4f {
    let p = position.xy;
    let dir = u.curl.xy;
    let fold = u.curl.z;
    let s = dot(p - u.frame.zw, dir);
    // Across the fold, -1 at one end of the screen to 1 at the other.
    let across_dir = vec2f(-dir.y, dir.x);
    let extent = 0.5 * (abs(across_dir.x) * u.frame.x + abs(across_dir.y) * u.frame.y);
    let across = clamp(dot(p - 0.5 * u.frame.xy, across_dir) / max(extent, 1.0), -1.0, 1.0);
    let radius = max(u.curl.w * (1.0 + CONE_RADIUS * across), 1.0);
    let flap = FLAP * (1.0 + CONE_FLAP * across);

    if (s > fold) {
        // The flap: the sheet's back, turned over, above the sheet, lit
        // more toward its far edge...
        let back_at = fold - PI * radius - (s - fold) / flap;
        let q = p - dir * (s - back_at);
        if (on_sheet(q)) {
            let light = mix(0.62, 1.0, smoothstep(0.0, 3.0 * radius, s - fold));
            return vec4f(PAPER * light + sheet(q) * THROUGH, 1.0);
        }
        // ...else the sheet as it was, in the flap's shadow near its edge.
        let outside = length(max(max(-q, q - u.frame.xy), vec2f(0.0)));
        let shade = clamp(1.0 - outside * flap / (1.5 * radius), 0.0, 1.0);
        return vec4f(sheet(p) * (1.0 - 0.55 * shade * shade), 1.0);
    }
    if (s > fold - radius) {
        let x = clamp((fold - s) / radius, 0.0, 1.0);
        let under = asin(x);
        // Over the cylinder: the paper back, lit across the curve.
        let over = PI - under;
        let q_over = p - dir * (s - (fold - radius * over));
        if (on_sheet(q_over)) {
            let light = 0.4 + 0.55 * sin(over);
            return vec4f(PAPER * light + sheet(q_over) * THROUGH * light, 1.0);
        }
        // Under it: the front, darkening as it turns away.
        let q_under = p - dir * (s - (fold - radius * under));
        if (on_sheet(q_under)) {
            return vec4f(sheet(q_under) * mix(0.45, 1.0, cos(under)), 1.0);
        }
    }
    // The new world, in the curl's soft shadow near the fold.
    let shadow = 0.65 * clamp(1.0 - (fold - s) / (3.0 * radius), 0.0, 1.0);
    return vec4f(0.0, 0.0, 0.0, shadow * shadow);
}
