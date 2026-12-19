// fluoddity-scr (ours, not Fluoddity-Web's): rebirth. The particles of one
// index range are put back as fresh entities round a point of the world,
// for evolution: a lineage that dies is reborn as its parent's child,
// budding off next to the parent's body.
#include "common.wgsl"
#include "hash.wgsl"

struct RespawnUniforms {
    // x: first index   y: one past the last   z: config_index (i)   w: seed (i)
    range  : vec4u,
    // xy: the centre, world units   z: radius, world units   w: the sprite size
    place  : vec4f,
}

@group(0) @binding(0) var<uniform> u : RespawnUniforms;
@group(0) @binding(1) var<storage, read_write> entities : array<Entity>;

@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) id : vec3u) {
    let index = id.x + u.range.x;
    if (index >= u.range.y || index >= arrayLength(&entities)) { return; }
    // A disc round the centre: hashed by index and seed, so a rebirth is
    // reproducible and two in a row land differently.
    let key = vec2f(f32(index), f32(u.range.w));
    let angle = 6.2831853 * hash(key);
    let r = u.place.z * sqrt(hash(key + vec2f(17.3, 5.1)));
    let pos = u.place.xy + r * vec2f(cos(angle), sin(angle));
    let vel = 0.00005 * (hash4(key + vec2f(2.7, 9.4)).xy * 2.0 - 1.0);
    entities[index] = make_entity_reset(pos, vel, u.place.w, bitcast<i32>(u.range.z));
}
