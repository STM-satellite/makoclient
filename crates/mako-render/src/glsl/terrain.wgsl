// The same vertices as in shader.wgsl.
struct MakoAdapterFrame {
    view_proj: mat4x4<f32>,
    light: vec4<f32>,
    extra: vec4<f32>,
    origin: vec4<i32>,
    eye: vec4<f32>,
};

struct MakoAdapterTiles {
    tiles: array<vec4<f32>, 4096>,
};

@group(2) @binding(0) var<uniform> mako_adapter_frame: MakoAdapterFrame;
@group(2) @binding(1) var<storage, read> mako_adapter_statics: MakoAdapterTiles;
@group(2) @binding(4) var<storage, read> mako_adapter_origins: array<vec4<i32>>;
@group(2) @binding(6) var<storage, read> mako_adapter_palettes: array<u32>;

struct MakoAdapterInput {
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
    @location(0) packed: vec3<u32>,
    @location(1) section: u32,
    @location(5) entity: i32,
};

fn mako_adapter_corner_uv(face: u32, corner: u32) -> vec2<f32> {
    let hi = f32((corner >> 1u) & 1u);
    let lo = f32(((corner + 1u) >> 1u) & 1u);
    if face == 0u {
        return vec2<f32>(lo, 1.0 - hi);
    }
    if face == 1u {
        return vec2<f32>(lo, hi);
    }
    return vec2<f32>(hi, lo);
}

fn mako_adapter_rotate_uv(uv: vec2<f32>, rotation: u32) -> vec2<f32> {
    if rotation == 1u {
        return vec2<f32>(uv.y, 1.0 - uv.x);
    }
    if rotation == 2u {
        return vec2<f32>(1.0 - uv.x, 1.0 - uv.y);
    }
    if rotation == 3u {
        return vec2<f32>(1.0 - uv.y, uv.x);
    }
    return uv;
}

// Normal in xyz, shade in w. Faces go up, down, north, south, east, west; plants and unshaded models have none.
fn mako_adapter_face(face: u32) -> vec4<f32> {
    switch face {
        case 1u: {
            return vec4<f32>(0.0, -1.0, 0.0, 0.5);
        }
        case 2u: {
            return vec4<f32>(0.0, 0.0, -1.0, 0.8);
        }
        case 3u: {
            return vec4<f32>(0.0, 0.0, 1.0, 0.8);
        }
        case 4u: {
            return vec4<f32>(1.0, 0.0, 0.0, 0.6);
        }
        case 5u: {
            return vec4<f32>(-1.0, 0.0, 0.0, 0.6);
        }
        default: {
            return vec4<f32>(0.0, 1.0, 0.0, 1.0);
        }
    }
}

fn mako_adapter_terrain(in: MakoAdapterInput, second: bool) -> MakoAdapterVertex {
    let w0 = in.packed.x;
    let w1 = in.packed.y;
    let w2 = in.packed.z;
    let face = (w0 >> 29u) & 7u;
    let whole = vec3<f32>(
        f32(w0 & 0x1FFu),
        f32((w0 >> 9u) & 0x1FFu),
        f32((w0 >> 18u) & 0x1FFu),
    );
    let tint_top = (w2 >> 31u) << 6u;
    let tile = w1 & 0xFFFu;
    var overlay = 0u;
    var local: vec3<f32>;
    var tint_index: u32;
    var uv: vec2<f32>;
    var shade_face = face;
    if face == 7u {
        let fraction = vec3<f32>(
            f32((w2 >> 19u) & 7u),
            f32((w2 >> 22u) & 7u),
            f32((w2 >> 25u) & 7u),
        ) * 0.125;
        local = (whole + fraction - vec3<f32>(16.0)) * (1.0 / 16.0);
        tint_index = ((w1 >> 26u) & 0xFu) | (((w1 >> 30u) & 3u) << 4u) | tint_top;
        uv = vec2<f32>(f32((w1 >> 12u) & 0x7Fu), f32((w1 >> 19u) & 0x7Fu)) * (1.0 / 64.0);
        shade_face = (w2 >> 28u) & 7u;
    } else {
        let bias = select(vec3<f32>(0.0), vec3<f32>(16.0, 0.0, 16.0), face == 6u);
        local = (whole - bias) * (1.0 / 16.0);
        overlay = (w1 >> 12u) & 0xFFFu;
        tint_index = ((w1 >> 24u) & 0xFu) | (((w1 >> 30u) & 3u) << 4u) | tint_top;
        let corner = (w0 >> 27u) & 3u;
        uv = mako_adapter_rotate_uv(mako_adapter_corner_uv(face, corner), (w1 >> 28u) & 3u);
    }

    var v = mako_adapter_blank();
    let section = mako_adapter_origins[in.section];
    v.position = vec4<f32>(
        vec3<f32>(section.xyz - mako_adapter_frame.origin.xyz) + local,
        1.0,
    );
    let look = mako_adapter_face(shade_face);
    v.normal = look.xyz;
    // The way u grows, except on rotated tiles.
    if abs(look.x) > 0.5 {
        v.tangent = vec4<f32>(0.0, 0.0, -look.x, 1.0);
    } else if abs(look.z) > 0.5 {
        v.tangent = vec4<f32>(look.z, 0.0, 0.0, 1.0);
    }
    let rect = mako_adapter_statics.tiles[select(tile, overlay, second)];
    v.tex_coord = vec4<f32>(mix(rect.xy, rect.zw, uv), 0.0, 1.0);
    v.mid_tex_coord = vec4<f32>((rect.xy + rect.zw) * 0.5, 0.0, 1.0);
    v.light_coord = vec4<f32>(f32((w2 >> 8u) & 0xFFu), f32(w2 & 0xFFu), 0.0, 1.0);

    var steps = (w2 >> 16u) & 7u;
    // In 1.21.11 model vertices 7 stands for 0.8.
    if face == 7u && steps == 7u && mako_adapter_frame.extra.w > 0.0 {
        steps = 8u;
    }
    let occlusion = 1.0 - select(0.2, 0.1, face == 7u) * f32(steps);
    let packed = mako_adapter_palettes[bitcast<u32>(section.w) + tint_index];
    let tint = vec3<f32>(
        f32((packed >> 16u) & 0xFFu),
        f32((packed >> 8u) & 0xFFu),
        f32(packed & 0xFFu),
    ) * (1.0 / 255.0);
    let boss = bitcast<f32>(mako_adapter_frame.origin.w);
    // The 1.21.11 Nether lights the top and the bottom of blocks alike.
    let nether = mako_adapter_frame.extra.x < -0.5 && (shade_face < 2u || shade_face > 5u);
    let shade = select(1.0, select(look.w, 0.9, nether), MAKO_ADAPTER_OLD_LIGHTING);
    // Where a face has two layers, only the second one has the tint.
    v.color = vec4<f32>(
        select(vec3<f32>(1.0), tint, second || overlay == 0u)
            * (select(occlusion, 1.0, MAKO_ADAPTER_SEPARATE_AO) * shade)
            * mix(vec3<f32>(1.0), vec3<f32>(0.85, 0.73, 0.73), boss),
        select(1.0, occlusion, MAKO_ADAPTER_SEPARATE_AO),
    );
    v.entity = vec4<f32>(f32(in.entity >> 4u), 0.0, f32(in.entity & 15), 0.0);
    v.one_sided = select(0.0, 1.0, face == 7u);
    v.hidden = second && overlay == 0u;
    return v;
}

fn mako_adapter_base(in: MakoAdapterInput) -> MakoAdapterVertex {
    return mako_adapter_terrain(in, false);
}

// The coloured edge on the sides of grass blocks, which shader.wgsl mixes in and a pack gets as a face of its own.
fn mako_adapter_overlay(in: MakoAdapterInput) -> MakoAdapterVertex {
    return mako_adapter_terrain(in, true);
}
