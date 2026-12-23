struct Sky {
    view_proj: mat4x4<f32>,
    origin_x: vec4<f32>,
    origin_y: vec4<f32>,
    origin_c: vec4<f32>,
    ray_x: vec4<f32>,
    ray_y: vec4<f32>,
    ray_c: vec4<f32>,
    celestial: mat4x4<f32>,
    sky: vec4<f32>,
    fog: vec4<f32>,
    void_color: vec4<f32>,
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> sky: Sky;
@group(0) @binding(1) var body: texture_2d<f32>;
@group(0) @binding(2) var body_sampler: sampler;

struct VertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};

const SKY_DEPTH: f32 = 0.9999995;
const PLANE_HEIGHT: f32 = 16.0;

fn behind_everything(clip: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(clip.xy, clip.w * SKY_DEPTH, clip.w);
}

@vertex
fn vs_flat(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = behind_everything(sky.view_proj * vec4<f32>(v.pos, 1.0));
    out.pos = v.pos;
    out.uv = v.uv;
    out.color = v.color;
    return out;
}

@vertex
fn vs_plane(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = vec4<f32>(v.pos.xy, SKY_DEPTH, 1.0);
    out.pos = (sky.origin_x * v.pos.x + sky.origin_y * v.pos.y + sky.origin_c).xyz;
    out.uv = v.uv;
    out.color = vec4<f32>((sky.ray_x * v.pos.x + sky.ray_y * v.pos.y + sky.ray_c).xyz, 1.0);
    return out;
}

@vertex
fn vs_celestial(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = behind_everything(sky.view_proj * (sky.celestial * vec4<f32>(v.pos, 1.0)));
    out.pos = v.pos;
    out.uv = v.uv;
    out.color = v.color;
    return out;
}

@fragment
fn fs_plane(v: VertexOut) -> @location(0) vec4<f32> {
    let origin = v.pos;
    let dir = v.color.xyz;
    let up = dir.y > 0.0;
    // The dark plane lies at the horizon height (the eye height above it, 16 when the eye is at or below it).
    let drop = select(PLANE_HEIGHT, sky.params.w, sky.params.w > 0.01);
    let height = select(-drop, PLANE_HEIGHT, up);
    let t = select(1.0e9, (height - origin.y) / dir.y, abs(dir.y) > 1.0e-9);
    let hit = origin + dir * t;
    let base = select(sky.void_color.rgb, sky.sky.rgb, up);
    // Linear fog on the distance to the plane, measured against the real client: the upper plane fades to the
    // fog colour at 1.13 x the fog range and the lower one at 0.79 x, both starting 6 blocks "behind" the eye.
    let reach = select(0.79, 1.13, up) * sky.params.y;
    let f = clamp((length(hit) + 6.0) / (reach + 6.0), 0.0, 1.0);
    return vec4<f32>(mix(base, sky.fog.rgb, f), 1.0);
}

@fragment
fn fs_color(v: VertexOut) -> @location(0) vec4<f32> {
    return v.color;
}

@fragment
fn fs_star(v: VertexOut) -> @location(0) vec4<f32> {
    return vec4<f32>(v.color.rgb * sky.params.x, v.color.a * sky.params.x * sky.params.z);
}

@fragment
fn fs_body(v: VertexOut) -> @location(0) vec4<f32> {
    let texel = textureSample(body, body_sampler, v.uv);
    return vec4<f32>(texel.rgb, texel.a * sky.params.z);
}

struct Layer {
    rotation: mat4x4<f32>,
    params: vec4<f32>,
};

@group(1) @binding(0) var<uniform> layer: Layer;

fn cube_uv(d: vec3<f32>, size: vec2<f32>) -> vec2<f32> {
    let a = abs(d);
    var face = 0u;
    var st = vec2<f32>(0.0);
    if a.y >= a.x && a.y >= a.z {
        if d.y < 0.0 {
            face = 0u;
            st = vec2<f32>(d.x, d.z) / a.y;
        } else {
            face = 1u;
            st = vec2<f32>(d.x, -d.z) / a.y;
        }
    } else if a.z >= a.x {
        if d.z > 0.0 {
            face = 2u;
            st = vec2<f32>(-d.x, -d.y) / a.z;
        } else {
            face = 4u;
            st = vec2<f32>(d.x, -d.y) / a.z;
        }
    } else if d.x < 0.0 {
        face = 3u;
        st = vec2<f32>(-d.z, -d.y) / a.x;
    } else {
        face = 5u;
        st = vec2<f32>(d.z, -d.y) / a.x;
    }
    let inset = 0.5 / (size / vec2<f32>(3.0, 2.0));
    let local = clamp(st * 0.5 + 0.5, inset, vec2<f32>(1.0) - inset);
    let cell = vec2<f32>(f32(face % 3u), f32(face / 3u));
    return (cell + local) / vec2<f32>(3.0, 2.0);
}

@fragment
fn fs_layer(v: VertexOut) -> @location(0) vec4<f32> {
    let dir = v.color.xyz;
    let local = (layer.rotation * vec4<f32>(dir, 0.0)).xyz;
    let size = vec2<f32>(textureDimensions(body));
    let texel = textureSampleLevel(body, body_sampler, cube_uv(local, size), 0.0);
    let rgb = texel.rgb * layer.params.z;
    let f = texel.a * layer.params.x;
    var out = vec4<f32>(rgb, f);
    switch u32(layer.params.y) {
        case 2u: {
            out = vec4<f32>(mix(vec3<f32>(1.0), rgb, f), 1.0);
        }
        case 3u, 4u, 5u: {
            out = vec4<f32>(rgb * f, 1.0);
        }
        case 6u: {
            out = vec4<f32>(rgb, select(0.0, texel.a, layer.params.x > 0.0));
        }
        case 7u: {
            out = vec4<f32>(mix(vec3<f32>(0.5), rgb, f), 1.0);
        }
        default: {}
    }
    return out;
}
