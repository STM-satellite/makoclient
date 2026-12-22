// What an adapter makes of Mako's own vertices, for a translated `vs_main`. See `wgsl.rs`.
struct MakoAdapterVertex {
    position: vec4<f32>,
    color: vec4<f32>,
    normal: vec3<f32>,
    tex_coord: vec4<f32>,
    // Block light in x and sky light in y, from 0 to 240.
    light_coord: vec4<f32>,
    entity: vec4<f32>,
    mid_tex_coord: vec4<f32>,
    tangent: vec4<f32>,
    // 1.0 if the back of this face must not show although the pipeline does not cull.
    one_sided: f32,
    // Leave this vertex (and so its whole face) out.
    hidden: bool,
};

fn mako_adapter_blank() -> MakoAdapterVertex {
    var v: MakoAdapterVertex;
    v.position = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    v.color = vec4<f32>(1.0);
    v.normal = vec3<f32>(0.0, 1.0, 0.0);
    v.tex_coord = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    v.light_coord = vec4<f32>(240.0, 240.0, 0.0, 1.0);
    v.entity = vec4<f32>(0.0);
    v.mid_tex_coord = v.tex_coord;
    v.tangent = vec4<f32>(1.0, 0.0, 0.0, 1.0);
    v.one_sided = 0.0;
    v.hidden = false;
    return v;
}
