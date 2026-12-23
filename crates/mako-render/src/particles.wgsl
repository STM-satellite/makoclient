struct Frame {
    view_proj: mat4x4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    light: vec4<f32>,
    fog_color_end: vec4<f32>,
    fog_eye_start: vec4<f32>,
    fog_hit: vec4<f32>,
    extra: vec4<f32>,
    origin: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var sheet: texture_2d<f32>;
@group(0) @binding(2) var sheet_sampler: sampler;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) rel: vec3<f32>,
};

fn level_brightness(level: f32) -> f32 {
    let b = clamp(level, 0.0, 15.0) / 15.0;
    let ambient = frame.light.z;
    return (b / (4.0 - 3.0 * b)) * (1.0 - ambient) + ambient;
}

fn lightmap(sky: f32, block: f32) -> vec3<f32> {
    let sun = frame.light.x;
    let s = level_brightness(sky) * (sun * 0.95 + 0.05);
    let b = level_brightness(block) * (frame.light.w * 0.1 + 1.5);
    let s_rg = s * (sun * 0.65 + 0.35);
    let warm = vec3<f32>(b, b * ((b * 0.6 + 0.4) * 0.6 + 0.4), b * (b * b * 0.6 + 0.4));
    var c = clamp((vec3<f32>(s_rg, s_rg, s) + warm) * 0.96 + 0.03, vec3<f32>(0.0), vec3<f32>(1.0));
    if frame.extra.x > 0.5 {
        c = clamp(vec3<f32>(0.22, 0.28, 0.25) + c * 0.75, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if frame.extra.y > 0.0 {
        let peak = max(c.r, max(c.g, c.b));
        c = clamp(mix(c, c / peak, frame.extra.y), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let inv = vec3<f32>(1.0) - c;
    let boosted = vec3<f32>(1.0) - inv * inv * inv * inv;
    c = mix(c, boosted, frame.light.y);
    return clamp(c * 0.96 + 0.03, vec3<f32>(0.0), vec3<f32>(1.0));
}

@vertex
fn vs_main(
    @builtin(vertex_index) corner: u32,
    @location(0) position: vec3<f32>,
    @location(1) half_size: f32,
    @location(2) uv_rect: vec4<f32>,
    @location(3) color: vec4<f32>,
    @location(4) light: vec4<f32>,
) -> VertexOut {
    let cx = select(-1.0, 1.0, (corner & 1u) == 1u);
    let cy = select(-1.0, 1.0, (corner & 2u) == 2u);
    let flat = light.w > 0.5;
    let across = select(frame.right.xyz, vec3<f32>(1.0, 0.0, 0.0), flat);
    let along = select(frame.up.xyz, vec3<f32>(0.0, 0.0, 1.0), flat);
    // A turned square: 1/255..127/255 in the flag's byte is one whole turn.
    let turn = select(0.0, (light.w * 255.0 - 1.0) / 126.0 * 6.2831853, light.w > 0.0 && !flat);
    let x = cx * cos(turn) - cy * sin(turn);
    let y = cx * sin(turn) + cy * cos(turn);
    let local = position - frame.origin.xyz + (across * x + along * y) * half_size;
    var out: VertexOut;
    out.clip = frame.view_proj * vec4<f32>(local, 1.0);
    out.uv = vec2<f32>(
        select(uv_rect.x, uv_rect.z, cx > 0.0),
        select(uv_rect.w, uv_rect.y, cy > 0.0),
    );
    let lit = select(lightmap(light.x * 15.0, light.y * 15.0), vec3<f32>(1.0), light.z > 0.5);
    out.color = vec4<f32>(color.rgb * lit, color.a);
    out.rel = local - frame.fog_eye_start.xyz;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let texel = textureSample(sheet, sheet_sampler, in.uv);
    let c = texel * in.color;
    if c.a <= 0.004 {
        discard;
    }
    var f: f32;
    if frame.fog_eye_start.w < 0.0 {
        f = 1.0 - exp(-frame.fog_color_end.w * length(in.rel));
    } else {
        f = clamp(
            (length(in.rel) - frame.fog_eye_start.w) / (frame.fog_color_end.w - frame.fog_eye_start.w),
            0.0,
            1.0,
        );
    }
    return vec4<f32>(mix(c.rgb, frame.fog_color_end.rgb, f), c.a);
}
