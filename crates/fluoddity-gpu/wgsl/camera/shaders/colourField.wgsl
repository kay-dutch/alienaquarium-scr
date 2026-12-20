// fluoddity-scr (ours, not Fluoddity-Web's): the colour field. Each live
// particle adds the direction of its hue round the hue circle (cos, sin)
// and a count to its cell of a coarse grid (`camBrushUniforms.wgsl`), so the
// particle view can move a particle's hue toward the circular mean of the
// hues around it: a body whose hues spread round the wheel (two rules
// merged, a metamorphosis) takes one colour rather than the grey its
// sprites' light adds up to. The grid is cleared before this runs.
#include "common.wgsl"
#include "camBrushUniforms.wgsl"

@group(0) @binding(0) var<uniform> u : CamBrushUniforms;
@group(0) @binding(1) var<storage, read> entities : array<Entity>;
@group(0) @binding(2) var<storage, read_write> field : array<atomic<i32>>;

@compute @workgroup_size(64)
fn cs_main(@builtin(global_invocation_id) id : vec3u) {
    if (id.x >= arrayLength(&entities)) { return; }
    let e = entities[id.x];
    if (e_is_dead(e) || color_mode() == MODE_SWATCH) { return; }
    let k = field_index(vec2i(floor(field_coord(e_pos(e)))));
    let a = signal_hue(e_col_params(e), e_config_index(e)) * 6.2831853;
    atomicAdd(&field[k], i32(round(cos(a) * FIELD_SCALE)));
    atomicAdd(&field[k + 1u], i32(round(sin(a) * FIELD_SCALE)));
    atomicAdd(&field[k + 2u], 1);
}
