// fluoddity-scr (ours, not Fluoddity-Web's): the particles counted per cell
// of a coarse grid over the world, for the framing to find the bodies
// without reading every particle back. Mirrors `metrics::density` in
// fluoddity-core (the same binning, clamped in), except that dead particles
// are not counted.
#include "common.wgsl"

struct DensityUniforms {
    // xy: grid cells across and down (u32)   z: particles (u32)   w: unused
    grid : vec4u,
    // xy: the world's half extent   zw: unused
    half : vec4f,
}

@group(0) @binding(0) var<uniform> u : DensityUniforms;
@group(0) @binding(1) var<storage, read> entities : array<Entity>;
@group(0) @binding(2) var<storage, read_write> counts : array<atomic<u32>>;

@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) id : vec3u) {
    if (id.x >= u.grid.z) { return; }
    let e = entities[id.x];
    if (e_is_dead(e)) { return; }
    let p = e_pos(e);
    let w = u.grid.x;
    let h = u.grid.y;
    let uv = clamp((p / u.half.xy) * 0.5 + 0.5, vec2f(0.0), vec2f(0.999999));
    let cell = u32(uv.y * f32(h)) * w + u32(uv.x * f32(w));
    atomicAdd(&counts[cell], 1u);
}
