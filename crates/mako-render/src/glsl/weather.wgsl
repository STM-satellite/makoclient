// The same streaks as in weather.wgsl one folder up. Rain and snow are in one buffer but have a texture each, so
// there is an adapter for either that leaves the other out. The light is in the light coordinates, not in the color.
struct MakoAdapterWeather {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>,
    origin: vec4<f32>,
};

@group(2) @binding(0) var<uniform> mako_adapter_weather: MakoAdapterWeather;

struct MakoAdapterInput {
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
    @location(0) column: vec3<f32>,
    // Snow in the first byte, sky light in the second and block light in the third.
    @location(1) flags: u32,
};

fn mako_adapter_column_random(x: f32, z: f32) -> f32 {
    var h = bitcast<u32>(i32(x)) * 1664525u ^ bitcast<u32>(i32(z)) * 1013904223u;
    h = (h ^ (h >> 13u)) * 1540483477u;
    h = h ^ (h >> 15u);
    return f32(h & 65535u) / 65536.0;
}

fn mako_adapter_streak(in: MakoAdapterInput, snow: bool) -> MakoAdapterVertex {
    var v = mako_adapter_blank();
    v.hidden = ((in.flags & 1u) == 1u) != snow;
    // (0, 0), (1, 0), (1, 1) and (0, 0), (1, 1), (0, 1).
    let c = vec2<f32>(
        select(0.0, 1.0, in.index == 1u || in.index == 2u || in.index == 4u),
        select(0.0, 1.0, in.index == 2u || in.index == 4u || in.index == 5u),
    );
    let radius = mako_adapter_weather.params.y;
    let eye = mako_adapter_weather.eye;
    let column = in.column - mako_adapter_weather.origin.xyz;
    let center = vec2<f32>(column.x + 0.5, column.z + 0.5);
    let offset = center - eye.xz;
    let dist2 = dot(offset, offset);
    let dir = offset / max(sqrt(dist2), 0.001);
    let right = vec2<f32>(-dir.y, dir.x);
    let xz = center + right * (c.x - 0.5);
    let y_rel = mix(max(eye.y - radius, column.y), max(eye.y + radius, column.y), c.y);
    let y = y_rel + mako_adapter_weather.origin.y;
    let r = mako_adapter_column_random(in.column.x, in.column.z);
    let t = eye.w;
    let near = 1.0 - dist2 / (radius * radius);
    var uv = vec2<f32>(c.x, y * 0.25 + t * (1.875 + r * 0.625) + r * 3.0);
    var falloff = near * 0.5 + 0.5;
    if snow {
        uv = vec2<f32>(c.x + sin(t * 0.6 + r * 6.2831) * 0.12, y * 0.25 + t * (0.35 + r * 0.1) + r);
        falloff = near * 0.3 + 0.5;
    }
    v.position = vec4<f32>(xz.x, y_rel, xz.y, 1.0);
    v.color = vec4<f32>(1.0, 1.0, 1.0, clamp(falloff, 0.0, 1.0) * mako_adapter_weather.params.x);
    v.tex_coord = vec4<f32>(uv, 0.0, 1.0);
    v.mid_tex_coord = v.tex_coord;
    let light = vec2<f32>(f32((in.flags >> 16u) & 255u), f32((in.flags >> 8u) & 255u));
    v.light_coord = vec4<f32>(light * 16.0, 0.0, 1.0);
    // A streak looks at the camera, but stays upright.
    v.normal = vec3<f32>(-dir.x, 0.0, -dir.y);
    v.tangent = vec4<f32>(right.x, 0.0, right.y, 1.0);
    return v;
}

fn mako_adapter_rain(in: MakoAdapterInput) -> MakoAdapterVertex {
    return mako_adapter_streak(in, false);
}

fn mako_adapter_snow(in: MakoAdapterInput) -> MakoAdapterVertex {
    return mako_adapter_streak(in, true);
}
