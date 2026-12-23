@group(0) @binding(0) var sheet: texture_2d<f32>;
@group(0) @binding(1) var sheet_sampler: sampler;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alpha: f32,
    @location(2) tint: f32,
};

@vertex
fn vs_main(
    @location(0) clip: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) alpha: f32,
    @location(3) tint: f32,
) -> VertexOut {
    var out: VertexOut;
    out.clip = vec4<f32>(clip.xy, 0.0, clip.w);
    out.uv = uv;
    out.alpha = alpha;
    out.tint = tint;
    return out;
}

@fragment
fn fs_main(v: VertexOut) -> @location(0) vec4<f32> {
    let texel = textureSample(sheet, sheet_sampler, v.uv);
    return vec4<f32>(texel.rgb * v.tint, texel.a * v.alpha);
}

@fragment
fn fs_vignette(v: VertexOut) -> @location(0) vec4<f32> {
    let texel = textureSample(sheet, sheet_sampler, v.uv);
    return vec4<f32>(clamp(texel.rgb * v.tint * v.alpha, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

// Nausea adds the picture to the view in a fixed green (measured: 0.2, 0.4, 0.2 at full).
@fragment
fn fs_nausea(v: VertexOut) -> @location(0) vec4<f32> {
    let texel = textureSample(sheet, sheet_sampler, v.uv);
    return vec4<f32>(texel.rgb * vec3<f32>(0.2, 0.4, 0.2) * v.alpha, 0.0);
}
