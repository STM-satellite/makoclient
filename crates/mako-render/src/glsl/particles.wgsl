// The same instances as in particles.wgsl one folder up, a strip of four vertices each. The light is in the light
// coordinates, not in the color.
struct MakoAdapterFrame {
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

@group(2) @binding(0) var<uniform> mako_adapter_frame: MakoAdapterFrame;

struct MakoAdapterInput {
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) half_size: f32,
    @location(2) uv_rect: vec4<f32>,
    @location(3) color: vec4<f32>,
    // Sky light in x and block light in y, from 0 to 1; z is 1 for full brightness. w is 1 for
    // lying flat, and up to a half a turn of the square.
    @location(4) light: vec4<f32>,
};

fn mako_adapter_particle(in: MakoAdapterInput) -> MakoAdapterVertex {
    var v = mako_adapter_blank();
    let right_side = (in.index & 1u) == 1u;
    let top_side = (in.index & 2u) == 2u;
    let lies = in.light.w > 0.5;
    let across = select(mako_adapter_frame.right.xyz, vec3<f32>(1.0, 0.0, 0.0), lies);
    let along = select(mako_adapter_frame.up.xyz, vec3<f32>(0.0, 0.0, 1.0), lies);
    let turns = in.light.w > 0.0 && !lies;
    let turn = select(0.0, (in.light.w * 255.0 - 1.0) / 126.0 * 6.2831853, turns);
    let x = select(-1.0, 1.0, right_side);
    let y = select(-1.0, 1.0, top_side);
    let corner = across * (x * cos(turn) - y * sin(turn)) + along * (x * sin(turn) + y * cos(turn));
    v.position = vec4<f32>(in.position - mako_adapter_frame.origin.xyz + corner * in.half_size, 1.0);
    v.color = in.color;
    v.tex_coord = vec4<f32>(
        select(in.uv_rect.x, in.uv_rect.z, right_side),
        select(in.uv_rect.w, in.uv_rect.y, top_side),
        0.0,
        1.0,
    );
    v.mid_tex_coord = vec4<f32>((in.uv_rect.xy + in.uv_rect.zw) * 0.5, 0.0, 1.0);
    let light = select(in.light.yx, vec2<f32>(1.0), in.light.z > 0.5);
    v.light_coord = vec4<f32>(light * 240.0, 0.0, 1.0);
    // Towards the camera, or up.
    v.normal = select(cross(across, along), vec3<f32>(0.0, 1.0, 0.0), lies);
    // The way u grows.
    v.tangent = vec4<f32>(across * cos(turn) + along * sin(turn), 1.0);
    return v;
}
