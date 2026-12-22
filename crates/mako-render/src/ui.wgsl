struct Screen {
    size: vec2<f32>,
    pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var glyphs: texture_2d<f32>;
@group(0) @binding(2) var glyph_sampler: sampler;
@group(0) @binding(3) var gui: texture_2d<f32>;
@group(0) @binding(4) var backdrop: texture_2d<f32>;
@group(0) @binding(5) var linear_sampler: sampler;
@group(0) @binding(6) var theme: texture_2d<f32>;
@group(0) @binding(7) var icons: texture_2d<f32>;
@group(0) @binding(8) var glint: texture_2d<f32>;
@group(0) @binding(9) var repeat_sampler: sampler;
@group(0) @binding(10) var capes: texture_2d<f32>;

const GLINT_TILE: f32 = 16.0;
struct VertexIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) local: vec2<f32>,
    @location(4) half_size: vec2<f32>,
    @location(5) shape: vec2<f32>,
    @location(6) bounds: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) local: vec2<f32>,
    @location(3) half_size: vec2<f32>,
    @location(4) shape: vec2<f32>,
    @location(5) @interpolate(flat) bounds: vec4<f32>,
};

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    let ndc = vec2<f32>(v.pos.x / screen.size.x * 2.0 - 1.0, 1.0 - v.pos.y / screen.size.y * 2.0);
    out.clip = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = v.uv;
    out.color = v.color;
    out.local = v.local;
    out.half_size = v.half_size;
    out.shape = v.shape;
    out.bounds = v.bounds;
    return out;
}

fn rounded_coverage(v: VertexOut) -> f32 {
    let radius = v.shape.x;
    let q = abs(v.local) - v.half_size + vec2<f32>(radius, radius);
    let d = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - radius;
    return clamp(0.5 - d, 0.0, 1.0);
}

fn rotate(p: vec2<f32>, degrees: f32) -> vec2<f32> {
    let a = radians(degrees);
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

fn glint_color(v: VertexOut) -> vec3<f32> {
    let t = screen.pad.x;
    let p = v.local / GLINT_TILE;
    let first = rotate(p, 30.0) + vec2<f32>(t / 3.0, 0.0);
    let second = rotate(p, -60.0) + vec2<f32>(-t / 4.873, 0.0);
    let a = textureSampleLevel(glint, repeat_sampler, first, 0.0).rgb * v.color.rgb;
    let b = textureSampleLevel(glint, repeat_sampler, second, 0.0).rgb * v.color.rgb;
    return a * a + b * b;
}

/// The glint over a 1.21.11 item icon: v.local holds glint tiles (turned and moved on the CPU,
/// the real client's texture matrix), the quad's colour is the Glint Strength, and the product of
/// the texel with itself is added to the icon.
fn glint_item_color(v: VertexOut) -> vec3<f32> {
    let g = textureSampleLevel(glint, repeat_sampler, v.local, 0.0).rgb * v.color.rgb;
    return g * g;
}

@fragment
fn fs_main(v: VertexOut) -> @location(0) vec4<f32> {
    if (any(v.clip.xy < v.bounds.xy) || any(v.clip.xy > v.bounds.zw)) {
        discard;
    }
    if (v.shape.y > 6.2 && v.shape.y < 6.4) {
        // A 1.21.11 item icon's glint: masked by the icon's own alpha.
        let mask = textureSampleLevel(icons, glyph_sampler, v.uv, 0.0).a;
        if (mask < 0.1) {
            discard;
        }
        return vec4<f32>(glint_item_color(v), 0.0);
    }
    if (v.shape.y > 5.5 && v.shape.y < 6.5) {
        let mask = textureSampleLevel(gui, glyph_sampler, v.uv, 0.0).a;
        if (mask < 0.1) {
            discard;
        }
        return vec4<f32>(glint_color(v), 0.0);
    }
    let c = shade(v);
    return vec4<f32>(c.rgb * c.a, c.a);
}

fn shade(v: VertexOut) -> vec4<f32> {
    if (v.shape.y > 7.5) {
        // `Ui::soft_rect`: full inside, fading to nothing over `uv.x` pixels past the edge.
        let radius = v.shape.x;
        let q = abs(v.local) - v.half_size + vec2<f32>(radius, radius);
        let d = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - radius;
        return vec4<f32>(v.color.rgb, v.color.a * (1.0 - smoothstep(0.0, v.uv.x, d)));
    }
    if (v.shape.y > 6.5) {
        return textureSampleLevel(capes, linear_sampler, v.uv, 0.0) * v.color;
    }
    if (v.shape.y > 4.5) {
        let texel = textureSampleLevel(icons, glyph_sampler, v.uv, 0.0);
        var cover = 1.0;
        if (v.half_size.x > 0.0) {
            cover = rounded_coverage(v);
        }
        return texel * v.color * vec4<f32>(1.0, 1.0, 1.0, cover);
    }
    if (v.shape.y > 3.5) {
        let texel = textureSampleLevel(theme, linear_sampler, v.uv, 0.0);
        return texel * v.color * vec4<f32>(1.0, 1.0, 1.0, rounded_coverage(v));
    }
    if (v.shape.y > 2.5) {
        let uv = v.clip.xy / screen.size;
        let texel = textureSampleLevel(backdrop, linear_sampler, uv, 0.0).rgb;
        let rgb = mix(texel, v.color.rgb, v.color.a);
        return vec4<f32>(rgb, rounded_coverage(v));
    }
    if (v.shape.y > 1.5) {
        let texel = textureSampleLevel(gui, glyph_sampler, v.uv, 0.0);
        var cover = 1.0;
        if (v.half_size.x > 0.0) {
            cover = rounded_coverage(v);
        }
        return texel * v.color * vec4<f32>(1.0, 1.0, 1.0, cover);
    }
    if (v.shape.y > 0.5) {
        var coverage = textureSampleLevel(glyphs, glyph_sampler, v.uv, 0.0).r;
        if (v.shape.x > 0.5) {
            // A particle shape (`Ui::particle`): turned and scaled, so sampled smoothly.
            coverage = textureSampleLevel(glyphs, linear_sampler, v.uv, 0.0).r;
        }
        return vec4<f32>(v.color.rgb, v.color.a * coverage);
    }
    let radius = v.shape.x;
    let q = abs(v.local) - v.half_size + vec2<f32>(radius, radius);
    let d = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - radius;
    var coverage = clamp(0.5 - d, 0.0, 1.0);
    if (v.shape.y < 0.0) {
        coverage = coverage * clamp(0.5 + d - v.shape.y, 0.0, 1.0);
    }
    return vec4<f32>(v.color.rgb, v.color.a * coverage);
}
