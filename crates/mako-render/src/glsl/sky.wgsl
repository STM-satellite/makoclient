// The same vertices as in sky.wgsl one folder up. The projection matrix puts them behind everything.
struct MakoAdapterSky {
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

@group(2) @binding(0) var<uniform> mako_adapter_sky: MakoAdapterSky;

struct MakoAdapterInput {
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};

const MAKO_ADAPTER_PLANE_HEIGHT: f32 = 16.0;

fn mako_adapter_plane(in: MakoAdapterInput) -> MakoAdapterVertex {
    var v = mako_adapter_blank();
    let up = in.pos.y > 0.0;
    let below = mako_adapter_sky.params.w;
    let drop = select(MAKO_ADAPTER_PLANE_HEIGHT, below, below > 0.01);
    v.position = vec4<f32>(in.pos.x, select(-drop, MAKO_ADAPTER_PLANE_HEIGHT, up), in.pos.z, 1.0);
    v.normal = vec3<f32>(0.0, select(1.0, -1.0, up), 0.0);
    v.color = vec4<f32>(select(mako_adapter_sky.void_color.rgb, mako_adapter_sky.sky.rgb, up), 1.0);
    return v;
}

fn mako_adapter_glow(in: MakoAdapterInput) -> MakoAdapterVertex {
    var v = mako_adapter_blank();
    v.position = vec4<f32>(in.pos, 1.0);
    v.color = in.color;
    return v;
}

fn mako_adapter_star(in: MakoAdapterInput) -> MakoAdapterVertex {
    var v = mako_adapter_blank();
    v.position = mako_adapter_sky.celestial * vec4<f32>(in.pos, 1.0);
    v.color = vec4<f32>(
        in.color.rgb * mako_adapter_sky.params.x,
        in.color.a * mako_adapter_sky.params.x * mako_adapter_sky.params.z,
    );
    return v;
}

fn mako_adapter_body(in: MakoAdapterInput) -> MakoAdapterVertex {
    var v = mako_adapter_blank();
    v.position = mako_adapter_sky.celestial * vec4<f32>(in.pos, 1.0);
    v.tex_coord = vec4<f32>(in.uv, 0.0, 1.0);
    v.mid_tex_coord = v.tex_coord;
    v.color = vec4<f32>(1.0, 1.0, 1.0, mako_adapter_sky.params.z);
    return v;
}
