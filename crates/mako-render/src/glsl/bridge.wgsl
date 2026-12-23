// Lets Mako's own pipelines draw into a colortex0 that has another format: the picture goes to a target they can
// draw to, and what changed there comes back. The rest keeps its full range.
@group(0) @binding(0) var before: texture_2d<f32>;
@group(0) @binding(1) var after: texture_2d<f32>;

// A bit more than what rounding to 8 bits can change.
const SAME: f32 = 0.6 / 255.0;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let at = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(at * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_copy(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(before, vec2<i32>(at.xy), 0);
}

@fragment
fn fs_return(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let texel = vec2<i32>(at.xy);
    let was = clamp(textureLoad(before, texel, 0).rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let now = textureLoad(after, texel, 0);
    if all(abs(now.rgb - was) <= vec3<f32>(SAME)) {
        discard;
    }
    return now;
}
