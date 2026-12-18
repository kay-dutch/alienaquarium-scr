// fluoddity-scr (ours, not Fluoddity-Web's): a subtitle laid over the
// finished frame. The caption is rasterised on the CPU (`subtitles.rs`) into
// a premultiplied RGBA texture of its own size; this draws it as one quad,
// pixel for pixel, at `rect` (clip space), scaled by the fade's opacity.

struct SubtitleUniforms {
    // xy: the quad's lower left corner, zw: its upper right (clip space)
    rect : vec4f,
    // x: opacity 0..1   yzw: unused
    fade : vec4f,
}

@group(0) @binding(0) var<uniform> u : SubtitleUniforms;
@group(0) @binding(1) var caption : texture_2d<f32>;
@group(0) @binding(2) var caption_sampler : sampler;

struct VsOut {
    @builtin(position) clip : vec4f,
    @location(0) uv : vec2f,
}

@vertex
fn vs_main(@builtin(vertex_index) vi : u32) -> VsOut {
    // Strip order: (-,-) (+,-) (-,+) (+,+).
    let corner = vec2f(f32(vi & 1u), f32(vi >> 1u));
    var out : VsOut;
    out.clip = vec4f(mix(u.rect.xy, u.rect.zw, corner), 0.0, 1.0);
    // Row 0 of the image is its top.
    out.uv = vec2f(corner.x, 1.0 - corner.y);
    return out;
}

@fragment
fn fs_main(in : VsOut) -> @location(0) vec4f {
    return textureSampleLevel(caption, caption_sampler, in.uv, 0.0) * u.fade.x;
}
