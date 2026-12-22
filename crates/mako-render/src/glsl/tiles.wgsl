// The same vertices as in tiles.wgsl one folder up. They come without normals.
struct MakoAdapterFrame {
    view_proj: mat4x4<f32>,
    light: vec4<f32>,
    extra: vec4<f32>,
    origin: vec4<f32>,
};

@group(2) @binding(0) var<uniform> mako_adapter_frame: MakoAdapterFrame;

struct MakoAdapterInput {
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    // Sky light in x and block light in y, from 0 to 1.
    @location(3) light: vec2<f32>,
};

fn mako_adapter_tile(in: MakoAdapterInput) -> MakoAdapterVertex {
    var v = mako_adapter_blank();
    v.position = vec4<f32>(in.pos - mako_adapter_frame.origin.xyz, 1.0);
    v.tex_coord = vec4<f32>(in.uv, 0.0, 1.0);
    v.mid_tex_coord = v.tex_coord;
    v.light_coord = vec4<f32>(in.light.yx * 240.0, 0.0, 1.0);
    v.color = in.color;
    return v;
}
