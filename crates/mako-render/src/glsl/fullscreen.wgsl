struct MakoAdapterInput {
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
};

// One triangle over the screen; (0, 0) is the bottom left in positions and in texture coordinates.
fn mako_adapter_fullscreen(in: MakoAdapterInput) -> MakoAdapterVertex {
    var v = mako_adapter_blank();
    let at = vec2<f32>(f32((in.index << 1u) & 2u), f32(in.index & 2u));
    v.position = vec4<f32>(at, 0.0, 1.0);
    v.normal = vec3<f32>(0.0, 0.0, 1.0);
    v.tex_coord = vec4<f32>(at, 0.0, 1.0);
    v.mid_tex_coord = vec4<f32>(0.5, 0.5, 0.0, 1.0);
    return v;
}
