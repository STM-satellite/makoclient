// The same vertices as in clouds.wgsl one folder up. The cloud pattern is geometry here, so the texture is white.
struct MakoAdapterClouds {
    view_proj: mat4x4<f32>,
    color: vec4<f32>,
    fog: vec4<f32>,
    offset: vec4<f32>,
};

@group(2) @binding(0) var<uniform> mako_adapter_clouds: MakoAdapterClouds;

struct MakoAdapterInput {
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
    @location(0) pos: vec3<f32>,
    @location(1) shade: f32,
};

fn mako_adapter_cloud(in: MakoAdapterInput) -> MakoAdapterVertex {
    var v = mako_adapter_blank();
    v.position = vec4<f32>(in.pos + mako_adapter_clouds.offset.xyz, 1.0);
    // A negative end of the fog is where the 1.21.11 layer has faded out.
    let reach = -mako_adapter_clouds.fog.w;
    let fade = select(1.0, 1.0 - clamp(length(v.position.xyz) / reach, 0.0, 1.0), reach > 0.0);
    v.color = vec4<f32>(mako_adapter_clouds.color.rgb * in.shade, mako_adapter_clouds.color.a * fade);
    // Each direction has its own shade: 1.0 top, 0.9 along x, 0.8 along z, 0.7 bottom.
    if in.shade < 0.75 {
        v.normal = vec3<f32>(0.0, -1.0, 0.0);
    } else if in.shade < 0.85 {
        v.normal = vec3<f32>(0.0, 0.0, 1.0);
    } else if in.shade < 0.95 {
        v.normal = vec3<f32>(1.0, 0.0, 0.0);
    }
    return v;
}
