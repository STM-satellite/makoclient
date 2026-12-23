// The same vertices as in entities.wgsl one folder up, and a second stream with what only packs need: normals, the
// light, and the color without that light in it. The color of the first stream, at location 2, is a lit one.
struct MakoAdapterFrame {
    view_proj: mat4x4<f32>,
    origin: vec4<f32>,
    glint: vec4<f32>,
};

struct MakoAdapterFog {
    color_end: vec4<f32>,
    eye_start: vec4<f32>,
    hit: vec4<f32>,
};

@group(2) @binding(0) var<uniform> mako_adapter_frame: MakoAdapterFrame;
@group(2) @binding(3) var<uniform> mako_adapter_fog: MakoAdapterFog;

struct MakoAdapterInput {
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(3) extra: vec2<f32>,
    @location(4) normal: vec4<f32>,
    // Block light in x and sky light in y, from 0 to 1.
    @location(5) light: vec4<f32>,
    @location(6) color: vec4<f32>,
};

fn mako_adapter_entity(in: MakoAdapterInput) -> MakoAdapterVertex {
    var v = mako_adapter_blank();
    v.position = vec4<f32>(in.pos - mako_adapter_frame.origin.xyz, 1.0);
    v.normal = in.normal.xyz;
    let uv = select(vec2<f32>(MAKO_ADAPTER_WHITE), in.uv, in.extra.x > 0.5);
    v.tex_coord = vec4<f32>(uv, 0.0, 1.0);
    v.mid_tex_coord = v.tex_coord;
    v.light_coord = vec4<f32>(in.light.xy * 240.0, 0.0, 1.0);
    // Packs only multiply, so the hit flash is a tint here.
    let hurt = in.extra.y > 0.0;
    let flash = clamp(abs(in.extra.y) * select(1.0, mako_adapter_fog.hit.w, hurt), 0.0, 1.0);
    let tint = select(vec3<f32>(1.0), mako_adapter_fog.hit.rgb, hurt);
    v.color = vec4<f32>(in.color.rgb * mix(vec3<f32>(1.0), tint, flash), in.color.a);
    return v;
}
