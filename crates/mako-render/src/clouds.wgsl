struct Clouds {
    view_proj: mat4x4<f32>,
    color: vec4<f32>,
    fog: vec4<f32>,
    offset: vec4<f32>,
};

@group(0) @binding(0) var<uniform> clouds: Clouds;

struct VertexIn {
    @location(0) pos: vec3<f32>,
    @location(1) shade: f32,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) rel: vec3<f32>,
    @location(1) shade: f32,
};

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    let rel = v.pos + clouds.offset.xyz;
    out.clip = clouds.view_proj * vec4<f32>(rel, 1.0);
    if clouds.fog.w < 0.0 {
        // The fading layer reaches past the far plane.
        out.clip.z = min(out.clip.z, out.clip.w * 0.999999);
    }
    out.rel = rel;
    out.shade = v.shade;
    return out;
}

@fragment
fn fs_main(v: VertexOut) -> @location(0) vec4<f32> {
    if clouds.fog.w < 0.0 {
        let fade = 1.0 - clamp(length(v.rel) / -clouds.fog.w, 0.0, 1.0);
        return vec4<f32>(clouds.color.rgb * v.shade, clouds.color.a * fade);
    }
    let start = clouds.offset.w;
    let end = clouds.fog.w;
    let f = clamp((length(v.rel) - start) / max(end - start, 0.001), 0.0, 1.0);
    let rgb = mix(clouds.color.rgb * v.shade, clouds.fog.rgb, f);
    // The 1.8.9 clouds fade to the fog colour but keep their own alpha: far clouds stay as a fog coloured veil.
    return vec4<f32>(rgb, clouds.color.a);
}

@fragment
fn fs_depth() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}
