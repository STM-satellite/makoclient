//! Puts Mako's vertices into the translated programs of a pack.
//!
//! A translated `vs_main` takes plain floats, but Mako's vertex buffers are packed. So that entry point becomes
//! an ordinary function, and a new `vs_main` unpacks the vertex with an adapter (the `.wgsl` files here) and
//! calls it. The fragment shader gets what OpenGL did after it, the alpha test, in the same way.

use std::ops::Range;

use mako_shaderpack::CompiledProgram;
use mako_shaderpack::layout::{
    CustomTexture, FRAGMENT_ENTRY, LIGHTMAP_BINDING, NOISETEX_BINDING, PackProperties,
    TEXTURES_GROUP, VERTEX_ENTRY, vertex,
};

use super::{
    PIXEL_REPEAT_SAMPLER_BINDING, PIXEL_SAMPLER_BINDING, REPEAT_SAMPLER_BINDING,
    SMOOTH_SAMPLER_BINDING,
};

const COMMON: &str = include_str!("common.wgsl");
const PACK_VERTEX: &str = "mako_adapter_pack_vertex";
const PACK_FRAGMENT: &str = "mako_adapter_pack_fragment";
/// What WebGPU guarantees to pass from the vertex to the fragment shader, less one for the facing.
const MAX_LOCATIONS: u32 = 15;
const ENTITY_INPUT: &str = "    @location(5) entity: i32,\n";

/// Which vertices go into a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Adapter {
    Fullscreen,
    Terrain,
    /// The second layer of terrain faces that have one.
    TerrainOverlay,
    Entity,
    SkyPlane,
    SkyGlow,
    SkyStar,
    SkyBody,
    Cloud,
    Tile,
    /// The columns with rain; those with snow are hidden.
    Rain,
    Snow,
    Particle,
    Crack,
}

impl Adapter {
    fn source(self) -> (&'static str, &'static str) {
        const TERRAIN: &str = include_str!("terrain.wgsl");
        const SKY: &str = include_str!("sky.wgsl");
        const WEATHER: &str = include_str!("weather.wgsl");
        match self {
            Self::Fullscreen => (include_str!("fullscreen.wgsl"), "mako_adapter_fullscreen"),
            Self::Terrain => (TERRAIN, "mako_adapter_base"),
            Self::TerrainOverlay => (TERRAIN, "mako_adapter_overlay"),
            Self::Entity => (include_str!("entities.wgsl"), "mako_adapter_entity"),
            Self::SkyPlane => (SKY, "mako_adapter_plane"),
            Self::SkyGlow => (SKY, "mako_adapter_glow"),
            Self::SkyStar => (SKY, "mako_adapter_star"),
            Self::SkyBody => (SKY, "mako_adapter_body"),
            Self::Cloud => (include_str!("clouds.wgsl"), "mako_adapter_cloud"),
            Self::Tile => (include_str!("tiles.wgsl"), "mako_adapter_tile"),
            Self::Rain => (WEATHER, "mako_adapter_rain"),
            Self::Snow => (WEATHER, "mako_adapter_snow"),
            Self::Particle => (include_str!("particles.wgsl"), "mako_adapter_particle"),
            Self::Crack => (include_str!("crack.wgsl"), "mako_adapter_crack"),
        }
    }
}

/// What `shaders.properties` says about the colors of the terrain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Light {
    /// `separateAo`: ambient occlusion is in the alpha of the color and not multiplied into the rest.
    pub separate_ao: bool,
    /// `oldLighting`: the sides of blocks are darker than their tops.
    pub old_lighting: bool,
}

impl Light {
    pub fn new(properties: &PackProperties) -> Self {
        Self {
            separate_ao: properties.separate_ao.unwrap_or(false),
            old_lighting: properties.old_lighting.unwrap_or(true),
        }
    }
}

/// What to add to the pack's own code.
#[derive(Debug, Clone, Copy)]
pub(super) struct Extras {
    pub adapter: Adapter,
    /// Drop fragments with this alpha or less in the first output, as Minecraft lets OpenGL do.
    pub alpha_test: Option<f32>,
    /// Hide the backs of faces that the adapter marks as one-sided.
    pub one_sided: bool,
    pub light: Light,
}

/// Whether the terrain pipelines for `program` need the block of each vertex.
pub(super) fn reads_entity(program: &CompiledProgram) -> bool {
    program.vertex_inputs.contains(&vertex::ENTITY)
}

/// `@location(0) name: type`, as a parameter or as a struct member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Field<'a> {
    whole: &'a str,
    name: &'a str,
    /// `name: type`
    plain: &'a str,
    location: Option<u32>,
    builtin: Option<&'a str>,
}

/// The parts of `text` between the commas that are not in brackets.
fn split_list(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0_usize, 0);
    for (at, c) in text.char_indices() {
        match c {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.extend(text.get(start..at));
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.extend(text.get(start..));
    parts
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

fn field(whole: &str) -> Option<Field<'_>> {
    let (mut plain, mut location, mut builtin) = (whole, None, None);
    while let Some(rest) = plain.strip_prefix('@') {
        let open = rest.find(['(', ' '])?;
        let (name, rest) = rest.split_at(open);
        let mut after = rest;
        if let Some(inner) = rest.strip_prefix('(') {
            let (value, rest) = inner.split_once(')')?;
            match name {
                "location" => location = value.trim().parse().ok(),
                "builtin" => builtin = Some(value.trim()),
                _ => {}
            }
            after = rest;
        }
        plain = after.trim_start();
    }
    let (name, _) = plain.split_once(':')?;
    Some(Field {
        whole,
        name: name.trim(),
        plain,
        location,
        builtin,
    })
}

fn fields(text: &str) -> Option<Vec<Field<'_>>> {
    split_list(text).into_iter().map(field).collect()
}

/// The entry point of a translated module.
struct Entry<'a> {
    source: &'a str,
    /// From `@vertex` or `@fragment` to the opening brace, without it.
    head: Range<usize>,
    params: Vec<Field<'a>>,
    /// The struct it returns, and its members.
    output: Option<(&'a str, Vec<Field<'a>>)>,
}

impl<'a> Entry<'a> {
    fn find(source: &'a str, stage: &str, name: &str) -> Option<Self> {
        let start = source.find(stage)?;
        let end = start + source.get(start..)?.find('{')?;
        let head = source.get(start..end)?;
        let call = format!("fn {name}(");
        let params = head.get(head.find(&call)? + call.len()..)?;
        let mut depth = 1_usize;
        let close = params.char_indices().find_map(|(at, c)| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(at)
        })?;
        let (params, rest) = params.split_at(close);
        let output = match rest.split_once("->") {
            Some((_, ty)) => {
                let ty = ty.trim();
                let open = format!("struct {ty} {{");
                let body = source.get(source.find(&open)? + open.len()..)?;
                let (body, _) = body.split_once('}')?;
                Some((ty, fields(body)?))
            }
            None => None,
        };
        Some(Self {
            source,
            head: start..end,
            params: fields(params)?,
            output,
        })
    }

    /// The module with the entry point as the ordinary function `name`.
    fn demoted(&self, name: &str) -> String {
        let params: Vec<&str> = self.params.iter().map(|param| param.plain).collect();
        let output = match &self.output {
            Some((ty, _)) => format!("-> {ty} "),
            None => String::new(),
        };
        let before = self.source.get(..self.head.start).unwrap_or_default();
        let after = self.source.get(self.head.end..).unwrap_or_default();
        format!("{before}fn {name}({}) {output}{after}", params.join(", "))
    }
}

/// Name and binding of a sampler that is not one of the translated program's own.
type OwnSampler = (&'static str, u32);

const SMOOTH: OwnSampler = ("mako_adapter_smooth", SMOOTH_SAMPLER_BINDING);
const REPEAT: OwnSampler = ("mako_adapter_repeat", REPEAT_SAMPLER_BINDING);

/// The sampler for a picture of the pack.
fn picture_sampler(blur: bool, clamp: bool) -> OwnSampler {
    match (blur, clamp) {
        (true, true) => SMOOTH,
        (true, false) => REPEAT,
        (false, true) => ("mako_adapter_pixel", PIXEL_SAMPLER_BINDING),
        (false, false) => ("mako_adapter_pixel_repeat", PIXEL_REPEAT_SAMPLER_BINDING),
    }
}

/// What the module calls the texture at `binding`, if it has it.
fn texture_name(source: &str, binding: u32) -> Option<&str> {
    let place = format!("@group({TEXTURES_GROUP}) @binding({binding})");
    let rest = source.get(source.find(&place)? + place.len()..)?;
    let (name, _) = rest.trim_start().strip_prefix("var ")?.split_once(':')?;
    Some(name.trim())
}

/// Some textures need other samplers than the rest: the terrain atlas has to stay sharp, but light is smooth, and
/// noise repeats. For the pictures of the pack, itself says how to read them.
fn own_samplers(source: &str, program: &CompiledProgram, pictures: &[CustomTexture]) -> String {
    let own = [(LIGHTMAP_BINDING, SMOOTH), (NOISETEX_BINDING, REPEAT)];
    let own = own
        .into_iter()
        .filter(|(binding, _)| !program.custom_textures.contains_key(binding));
    let custom = program.custom_textures.iter().filter_map(|(binding, at)| {
        let picture = pictures.get(*at)?;
        Some((*binding, picture_sampler(picture.blur, picture.clamp)))
    });
    let mut out = source.to_owned();
    let mut declared = Vec::new();
    for (texture, (sampler, binding)) in own.chain(custom) {
        let Some(texture) = texture_name(source, texture) else {
            continue;
        };
        for known in ["mako_linear_sampler", "mako_nearest_sampler"] {
            let used = format!("{texture}, {known}");
            if !out.contains(&used) {
                continue;
            }
            out = out.replace(&used, &format!("{texture}, {sampler}"));
            if !declared.contains(&binding) {
                declared.push(binding);
                out += &format!(
                    "\n@group({TEXTURES_GROUP}) @binding({binding}) var {sampler}: sampler;\n"
                );
            }
        }
    }
    out
}

/// The first location after those the vertex shader writes.
fn free_location(members: &[Field<'_>]) -> u32 {
    let used = members.iter().filter_map(|member| member.location).max();
    used.map_or(0, |used| used + 1)
}

/// The vertex and the fragment module of `program`, ready for a pipeline.
pub(super) fn modules(
    program: &CompiledProgram,
    pictures: &[CustomTexture],
    extras: Extras,
) -> Result<(String, String), String> {
    let unexpected = |stage| format!("the translated {stage} shader has an unexpected form");
    let source = own_samplers(&program.vertex_wgsl, program, pictures);
    let entry =
        Entry::find(&source, "@vertex", VERTEX_ENTRY).ok_or_else(|| unexpected("vertex"))?;
    let (_, members) = entry.output.as_ref().ok_or_else(|| unexpected("vertex"))?;
    let free = free_location(members);
    let one_sided = extras.one_sided && free < MAX_LOCATIONS;

    let mut args = Vec::with_capacity(entry.params.len());
    for param in &entry.params {
        args.push(match (param.builtin, param.location) {
            (Some("vertex_index"), _) => "in.index",
            (Some("instance_index"), _) => "in.instance",
            (None, Some(vertex::POSITION)) => "v.position",
            (None, Some(vertex::COLOR)) => "v.color",
            (None, Some(vertex::NORMAL)) => "v.normal",
            (None, Some(vertex::TEX_COORD)) => "v.tex_coord",
            (None, Some(vertex::LIGHT_COORD)) => "v.light_coord",
            (None, Some(vertex::ENTITY)) => "v.entity",
            (None, Some(vertex::MID_TEX_COORD)) => "v.mid_tex_coord",
            (None, Some(vertex::TANGENT)) => "v.tangent",
            _ => return Err(unexpected("vertex")),
        });
    }
    let mut outputs: Vec<String> = members.iter().map(|m| m.whole.to_owned()).collect();
    let mut values: Vec<String> = members
        .iter()
        .map(|member| match member.builtin {
            Some("position") => "position".to_owned(),
            _ => format!("out.{}", member.name),
        })
        .collect();
    let position = members
        .iter()
        .find(|member| member.builtin == Some("position"))
        .ok_or_else(|| unexpected("vertex"))?;
    if one_sided {
        outputs.push(format!(
            "@location({free}) @interpolate(flat) mako_adapter_one_sided: f32"
        ));
        values.push("v.one_sided".to_owned());
    }
    let (adapter, function) = extras.adapter.source();
    let [u, v] = crate::entities::white_uv();
    let mut adapter = adapter
        .replace("MAKO_ADAPTER_WHITE", &format!("{u:?}, {v:?}"))
        .replace(
            "MAKO_ADAPTER_SEPARATE_AO",
            if extras.light.separate_ao {
                "true"
            } else {
                "false"
            },
        )
        .replace(
            "MAKO_ADAPTER_OLD_LIGHTING",
            if extras.light.old_lighting {
                "true"
            } else {
                "false"
            },
        );
    if !reads_entity(program) {
        adapter = adapter
            .replace(ENTITY_INPUT, "")
            .replace("in.entity", "(-16)");
    }
    let vertex = format!(
        "{}\n{COMMON}\n{adapter}
struct MakoAdapterOutput {{
    {},
}}

@vertex
fn {VERTEX_ENTRY}(in: MakoAdapterInput) -> MakoAdapterOutput {{
    let v = {function}(in);
    let out = {PACK_VERTEX}({});
    // A face whose corners are all in one place outside the screen is not drawn.
    let position = select(out.{}, vec4<f32>(2.0, 2.0, 2.0, 1.0), v.hidden);
    return MakoAdapterOutput({});
}}
",
        entry.demoted(PACK_VERTEX),
        outputs.join(",\n    "),
        args.join(", "),
        position.name,
        values.join(", "),
    );

    let source = own_samplers(&program.fragment_wgsl, program, pictures);
    let fragment = fragment_module(&source, extras.alpha_test, one_sided.then_some(free))
        .ok_or_else(|| unexpected("fragment"))?;
    Ok((vertex, fragment))
}

fn fragment_module(
    source: &str,
    alpha_test: Option<f32>,
    one_sided: Option<u32>,
) -> Option<String> {
    let entry = Entry::find(source, "@fragment", FRAGMENT_ENTRY)?;
    let mut params: Vec<String> = entry.params.iter().map(|p| p.whole.to_owned()).collect();
    let mut before = String::new();
    if let Some(location) = one_sided {
        let facing = entry
            .params
            .iter()
            .find(|param| param.builtin == Some("front_facing"));
        let front = facing.map_or("mako_adapter_front", |param| param.name);
        if facing.is_none() {
            params.push(format!("@builtin(front_facing) {front}: bool"));
        }
        params.push(format!(
            "@location({location}) @interpolate(flat) mako_adapter_one_sided: f32"
        ));
        before = format!(
            "    if !{front} && mako_adapter_one_sided > 0.5 {{\n        discard;\n    }}\n"
        );
    }
    let args: Vec<&str> = entry.params.iter().map(|param| param.name).collect();
    let call = format!("{PACK_FRAGMENT}({})", args.join(", "));
    let (output, body) = match &entry.output {
        Some((ty, members)) => {
            let first = members.iter().find(|member| member.location == Some(0));
            let test = match first.zip(alpha_test) {
                Some((first, limit)) => {
                    let name = first.name;
                    format!("    if out.{name}.a <= {limit:?} {{\n        discard;\n    }}\n")
                }
                None => String::new(),
            };
            let body = format!("    let out = {call};\n{test}    return out;\n");
            (format!("-> {ty} "), body)
        }
        None => (String::new(), format!("    {call};\n")),
    };
    Some(format!(
        "{}\n@fragment\nfn {FRAGMENT_ENTRY}({}) {output}{{\n{before}{body}}}\n",
        entry.demoted(PACK_FRAGMENT),
        params.join(", "),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_read_with_all_their_attributes() -> Result<(), &'static str> {
        let text = "@location(0) @interpolate(flat, either) id: i32, @builtin(position) at: vec4<f32>, \
                    list: array<f32, 4>,";
        let found = fields(text).ok_or("not read")?;
        let names: Vec<_> = found
            .iter()
            .map(|f| (f.name, f.plain, f.location, f.builtin))
            .collect();
        assert_eq!(
            names,
            [
                ("id", "id: i32", Some(0), None),
                ("at", "at: vec4<f32>", None, Some("position")),
                ("list", "list: array<f32, 4>", None, None),
            ]
        );
        assert_eq!(free_location(&found), 1);
        assert_eq!(free_location(&[]), 0);
        Ok(())
    }

    #[test]
    fn fragment_shaders_keep_their_facing_and_get_the_alpha_test() -> Result<(), &'static str> {
        let source = "struct FragmentOutput {\n    @location(0) mako_out0_: vec4<f32>,\n}\n
@fragment \nfn fs_main(@location(0) uv: vec2<f32>, @builtin(front_facing) facing: bool) -> FragmentOutput {\n}";
        let made = fragment_module(source, Some(0.1), Some(3)).ok_or("not read")?;
        assert!(made.contains(
            "fn mako_adapter_pack_fragment(uv: vec2<f32>, facing: bool) -> FragmentOutput {"
        ));
        assert!(made.contains("if !facing && mako_adapter_one_sided > 0.5"));
        assert!(made.contains("let out = mako_adapter_pack_fragment(uv, facing);"));
        assert!(made.contains("if out.mako_out0_.a <= 0.1"));
        assert_eq!(made.matches("@fragment").count(), 1);
        assert_eq!(made.matches("front_facing").count(), 1);
        let faint = fragment_module(source, Some(0.004), None).ok_or("not read")?;
        assert!(faint.contains("if out.mako_out0_.a <= 0.004"));
        let plain = fragment_module(source, None, None).ok_or("not read")?;
        assert!(!plain.contains("discard"));
        assert!(fragment_module("fn main() {}", Some(0.1), None).is_none());
        Ok(())
    }

    #[test]
    fn the_lightmap_and_the_noise_get_their_own_samplers() {
        let source = "@group(1) @binding(12) \nvar mako_tex_lightmap: texture_2d<f32>;
@group(1) @binding(11) \nvar mako_tex_texture: texture_2d<f32>;
textureSample(mako_tex_lightmap, mako_linear_sampler, uv) + \
                      textureSample(mako_tex_texture, mako_linear_sampler, uv)";
        let made = own_samplers(source, &program(&[11, 12], &[]), &[]);
        assert!(made.contains("(mako_tex_lightmap, mako_adapter_smooth, uv)"));
        assert!(made.contains("(mako_tex_texture, mako_linear_sampler, uv)"));
        assert!(!made.contains("mako_adapter_repeat"));
    }

    fn program(textures: &[u32], custom: &[(u32, usize)]) -> CompiledProgram {
        let program = mako_shaderpack::Program::Final;
        let mut program = super::super::fixtures::program(program, &[0], textures);
        program.custom_textures = custom.iter().copied().collect();
        program
    }

    #[test]
    fn pictures_get_the_samplers_they_ask_for() {
        let picture = |blur, clamp| CustomTexture {
            path: "a.png".into(),
            png: Vec::new().into(),
            blur,
            clamp,
        };
        let pictures = [picture(false, false), picture(true, true)];
        // naga puts a `_` after names that end in a digit.
        let source = "@group(1) @binding(5) \nvar mako_tex_colortex5_: texture_2d<f32>;
@group(1) @binding(13) \nvar mako_tex_noisetex: texture_2d<f32>;
@group(1) @binding(8) \nvar mako_tex_depthtex0_: texture_2d<f32>;
textureSample(mako_tex_colortex5_, mako_linear_sampler, a);
textureSample(mako_tex_noisetex, mako_linear_sampler, a);
textureSample(mako_tex_depthtex0_, mako_nearest_sampler, a);";
        let program = program(&[5, 8, 13], &[(5, 0), (8, 1), (13, 1)]);
        let made = own_samplers(source, &program, &pictures);
        for text in [
            "(mako_tex_colortex5_, mako_adapter_pixel_repeat, a)",
            "(mako_tex_noisetex, mako_adapter_smooth, a)",
            "(mako_tex_depthtex0_, mako_adapter_smooth, a)",
            "@binding(33) var mako_adapter_pixel_repeat: sampler;",
        ] {
            assert!(made.contains(text), "{text}: {made}");
        }
        assert_eq!(made.matches("var mako_adapter_smooth").count(), 1);
        assert_eq!(picture_sampler(false, true).1, PIXEL_SAMPLER_BINDING);
        assert_eq!(picture_sampler(true, false), REPEAT);
    }
}
