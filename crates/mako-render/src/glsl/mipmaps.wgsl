// Makes one mip level of a colortex out of the one before it.
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Corner {
    let at = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Corner(vec4<f32>(at * 2.0 - 1.0, 0.0, 1.0), vec2<f32>(at.x, 1.0 - at.y));
}

// The middle of the new texel is the corner of four old ones, so the sampler averages them.
@fragment
fn fs_linear(in: Corner) -> @location(0) vec4<f32> {
    return textureSampleLevel(source, smooth_sampler, in.uv, 0.0);
}

// The same for formats that no sampler can filter.
@fragment
fn fs_box(in: Corner) -> @location(0) vec4<f32> {
    let last = vec2<i32>(textureDimensions(source, 0)) - 1;
    let first = min(vec2<i32>(in.position.xy) * 2, last);
    let next = min(first + 1, last);
    let above = textureLoad(source, first, 0) + textureLoad(source, vec2<i32>(next.x, first.y), 0);
    let below = textureLoad(source, vec2<i32>(first.x, next.y), 0) + textureLoad(source, next, 0);
    return (above + below) * 0.25;
}
