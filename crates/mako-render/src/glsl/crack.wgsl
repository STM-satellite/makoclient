// The same vertices as in crack.wgsl one folder up, and a second stream with what only packs need. Its texture is the
// block atlas. The color is what Minecraft gives cracks: the alpha test drops what is more than 4/5 transparent.
// They are fully lit, because the block under them, which they are multiplied with, has its light already.
struct MakoAdapterInput {
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
    // Relative to the render origin.
    @location(0) position: vec3<f32>,
    @location(3) normal: vec3<f32>,
    @location(4) uv: vec2<f32>,
    // The center of the crack's tile in the atlas.
    @location(6) middle: vec2<f32>,
};

fn mako_adapter_crack(in: MakoAdapterInput) -> MakoAdapterVertex {
    var v = mako_adapter_blank();
    v.position = vec4<f32>(in.position, 1.0);
    v.color = vec4<f32>(1.0, 1.0, 1.0, 0.5);
    v.normal = in.normal;
    v.tex_coord = vec4<f32>(in.uv, 0.0, 1.0);
    v.mid_tex_coord = vec4<f32>(in.middle, 0.0, 1.0);
    if abs(in.normal.y) > 0.7 {
        v.tangent = vec4<f32>(normalize(vec3<f32>(1.0, 0.0, 0.0) - in.normal * in.normal.x), 1.0);
    } else {
        v.tangent = vec4<f32>(normalize(vec3<f32>(in.normal.z, 0.0, -in.normal.x)), 1.0);
    }
    return v;
}
