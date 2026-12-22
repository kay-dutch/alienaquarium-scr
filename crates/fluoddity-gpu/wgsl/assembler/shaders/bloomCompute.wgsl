// fluoddity-scr (ours): the bloom chain as compute dispatches, all in one
// compute pass, instead of nine render passes (each render pass costs the CPU
// a render encoder and wgpu's tracking, whatever its size: ~0.6 ms a frame on
// the M1 Pro, half of `encoder.finish()`). The math is that of Fluoddity-Web
// 54ae1f4's bloomDownsample.wgsl and bloomUpsample.wgsl (MIT, Copyright (c)
// 2026 Jesse Gelders), sample for sample:
//
// - The same uv per output pixel as the fullscreen quad gives a fragment at
//   its centre: x = (x + 0.5) / w, y = 1 - (y + 0.5) / h (the quad's uv runs
//   up, a texture's rows down: every level is flipped, as before; the frame
//   assembly undoes it on the bloom fetch).
// - The same sampler, taps and weights.
// - The upsample's additive blend (One, One) is a read of the level below and
//   a sum: as the render path's blend unit does, but into a texture of its own
//   (a storage texture cannot be read and written in one dispatch).

struct BloomUniforms {
    // Down: xy source texel, z threshold, w first level (bool as i32 bits).
    // Up: xy source texel, z radius.
    params : vec4f,
}

@group(0) @binding(0) var<uniform> u : BloomUniforms;
@group(0) @binding(1) var source_tex : texture_2d<f32>;
@group(0) @binding(2) var source_sampler : sampler;
@group(0) @binding(3) var out_tex : texture_storage_2d<rgba16float, write>;
// Up only: the level the upsample adds into (the render path's destination).
@group(0) @binding(4) var base_tex : texture_2d<f32>;

// The uv the fullscreen quad interpolates to at pixel `id`'s centre.
fn quad_uv(id: vec2u, size: vec2u) -> vec2f {
    let s = vec2f(size);
    return vec2f((f32(id.x) + 0.5) / s.x, 1.0 - (f32(id.y) + 0.5) / s.y);
}

@compute @workgroup_size(8, 8)
fn cs_down(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(out_tex);
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let uv = quad_uv(gid.xy, size);
    let texel = u.params.xy;
    let a = textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f(-0.5, -0.5), 0.0).rgb;
    let b = textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f( 0.5, -0.5), 0.0).rgb;
    let c = textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f(-0.5,  0.5), 0.0).rgb;
    let d = textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f( 0.5,  0.5), 0.0).rgb;
    var color = (a + b + c + d) * 0.25;
    if (bitcast<i32>(u.params.w) != 0) {
        let brightness = max(color.r, max(color.g, color.b));
        color *= max(0.0, brightness - u.params.z) / max(brightness, 0.0001);
    }
    textureStore(out_tex, gid.xy, vec4f(color, 1.0));
}

@compute @workgroup_size(8, 8)
fn cs_up(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(out_tex);
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let uv = quad_uv(gid.xy, size);
    let texel = u.params.xy;
    let r = u.params.z;
    var sum = vec3f(0.0);
    sum += textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f( -r,  -r), 0.0).rgb * 1.0;
    sum += textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f(0.0,  -r), 0.0).rgb * 2.0;
    sum += textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f(  r,  -r), 0.0).rgb * 1.0;
    sum += textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f( -r, 0.0), 0.0).rgb * 2.0;
    sum += textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f(0.0, 0.0), 0.0).rgb * 4.0;
    sum += textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f(  r, 0.0), 0.0).rgb * 2.0;
    sum += textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f( -r,   r), 0.0).rgb * 1.0;
    sum += textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f(0.0,   r), 0.0).rgb * 2.0;
    sum += textureSampleLevel(source_tex, source_sampler, uv + texel * vec2f(  r,   r), 0.0).rgb * 1.0;
    sum /= 16.0;
    let base = textureLoad(base_tex, gid.xy, 0);
    textureStore(out_tex, gid.xy, vec4f(base.rgb + sum, base.a + 1.0));
}
