//! The `colortex` and `depthtex` textures of a pack: their formats, and which of the two copies of each
//! `colortex` (and `shadowcolor`) a program reads and writes.

use mako_shaderpack::layout::{
    BlendFactor, BlendOverride, BufferFormat, COLORTEX_TOTAL, DEPTHTEX_COUNT, DEPTHTEX0_BINDING,
    PackProperties, SHADOWCOLOR0_BINDING, TEXTURE_BINDING, colortex_binding,
};
use mako_shaderpack::{CompiledPack, CompiledProgram, Program};

use super::mipmaps::{MipChain, Mipmaps, level_count};
use crate::shadow_pass::{SHADOW_COLORS, ShadowColor};

pub(super) const COLORS: usize = COLORTEX_TOTAL as usize;
pub(super) const DEPTHS: usize = DEPTHTEX_COUNT as usize;
pub(super) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// How one `colortex` is stored.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Buffer {
    pub format: wgpu::TextureFormat,
    /// Those the pack's own format has. The others read as 0, or 1 for alpha, so nothing may write them.
    pub channels: wgpu::ColorWrites,
    /// Whether the GPU can blend into this format.
    pub blends: bool,
    pub clear: bool,
    /// Without one, `colortex0` is cleared to the fog, `colortex1` to white and the others to nothing.
    pub clear_color: Option<[f32; 4]>,
}

impl Buffer {
    pub fn clear_value(&self, buffer: usize, fog: [f32; 3]) -> wgpu::Color {
        let [r, g, b, a] = self.clear_color.unwrap_or(match buffer {
            0 => [fog[0], fog[1], fog[2], 1.0],
            1 => [1.0; 4],
            _ => [0.0; 4],
        });
        let channel = |channel, value: f32, missing| {
            if self.channels.contains(channel) {
                f64::from(value)
            } else {
                missing
            }
        };
        wgpu::Color {
            r: channel(wgpu::ColorWrites::RED, r, 0.0),
            g: channel(wgpu::ColorWrites::GREEN, g, 0.0),
            b: channel(wgpu::ColorWrites::BLUE, b, 0.0),
            a: channel(wgpu::ColorWrites::ALPHA, a, 1.0),
        }
    }
}

/// The channels an OpenGL format has.
fn channels(format: BufferFormat) -> wgpu::ColorWrites {
    let name = format.name();
    if format.has_alpha() {
        wgpu::ColorWrites::ALL
    } else if name.starts_with("RGB") || name.contains("_B") {
        wgpu::ColorWrites::COLOR
    } else if name.starts_with("RG") {
        wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN
    } else {
        wgpu::ColorWrites::RED
    }
}

/// The texture format that comes closest to one of OpenGL's, if a program can draw to it and read it with the
/// linear sampler on this device; `Rgba16Float` where it cannot, which every device has. Also for the integer
/// formats, as translated programs only know floats. What OpenGL's format cannot hold but this one can, the
/// programs clamp: see [`BufferFormat::output_clamp`].
fn texture_format(format: BufferFormat, features: wgpu::Features) -> wgpu::TextureFormat {
    use BufferFormat as B;
    use wgpu::TextureFormat as F;
    let close = match format {
        B::Rgba8 | B::Rgba2 | B::Rgba4 | B::Rgb5A1 | B::Rgb8 | B::R3G3B2 | B::Rgb565 => {
            F::Rgba8Unorm
        }
        B::R8 => F::R8Unorm,
        B::Rg8 => F::Rg8Unorm,
        B::Rgb10A2 => F::Rgb10a2Unorm,
        B::R11fG11fB10f => F::Rg11b10Ufloat,
        // No device has to be able to draw to these with 16 bits or a sign, but half floats come close.
        B::R16 | B::R16F | B::R8Snorm | B::R16Snorm => F::R16Float,
        B::Rg16 | B::Rg16F | B::Rg8Snorm | B::Rg16Snorm => F::Rg16Float,
        B::R32F => F::R32Float,
        B::Rg32F => F::Rg32Float,
        B::Rgb32F | B::Rgba32F => F::Rgba32Float,
        _ => F::Rgba16Float,
    };
    let can = close.guaranteed_format_features(features);
    let drawn = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let filtered = wgpu::TextureFormatFeatureFlags::FILTERABLE;
    if can.allowed_usages.contains(drawn) && can.flags.contains(filtered) {
        close
    } else {
        F::Rgba16Float
    }
}

fn blends(format: wgpu::TextureFormat, features: wgpu::Features) -> bool {
    let flags = format.guaranteed_format_features(features).flags;
    flags.contains(wgpu::TextureFormatFeatureFlags::BLENDABLE)
}

fn blend_factor(factor: BlendFactor) -> wgpu::BlendFactor {
    use wgpu::BlendFactor as F;
    match factor {
        BlendFactor::Zero => F::Zero,
        BlendFactor::One => F::One,
        BlendFactor::SrcColor => F::Src,
        BlendFactor::OneMinusSrcColor => F::OneMinusSrc,
        BlendFactor::DstColor => F::Dst,
        BlendFactor::OneMinusDstColor => F::OneMinusDst,
        BlendFactor::SrcAlpha => F::SrcAlpha,
        BlendFactor::OneMinusSrcAlpha => F::OneMinusSrcAlpha,
        BlendFactor::DstAlpha => F::DstAlpha,
        BlendFactor::OneMinusDstAlpha => F::OneMinusDstAlpha,
        BlendFactor::SrcAlphaSaturate => F::SrcAlphaSaturated,
    }
}

/// How `program` blends into its buffer with this number: what the pack says, or else `usual`.
pub(super) fn blend_state(
    properties: &PackProperties,
    program: Program,
    buffer: usize,
    usual: Option<wgpu::BlendState>,
) -> Option<wgpu::BlendState> {
    let set = u8::try_from(buffer).ok();
    match set.and_then(|buffer| properties.blend(program.name(), buffer)) {
        None => usual,
        Some(BlendOverride::Off) => None,
        Some(BlendOverride::Factors {
            src,
            dst,
            src_alpha,
            dst_alpha,
        }) => {
            let component = |src, dst| wgpu::BlendComponent {
                src_factor: blend_factor(src),
                dst_factor: blend_factor(dst),
                operation: wgpu::BlendOperation::Add,
            };
            Some(wgpu::BlendState {
                color: component(src, dst),
                alpha: component(src_alpha, dst_alpha),
            })
        }
    }
}

/// Which copy of each `colortex` holds what was written last.
pub(super) type Fronts = [usize; COLORS];

/// What a fullscreen program reads and writes. For `shadowcomp` the buffers are `shadowcolor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Turn<const N: usize> {
    /// Which copy of each buffer it reads.
    pub fronts: [usize; N],
    /// The buffer and the copy of each attachment.
    pub writes: Vec<(usize, usize)>,
    /// What the next program reads.
    pub after: [usize; N],
}

/// The `shadowcolor` textures.
#[derive(Debug, PartialEq)]
pub(super) struct ShadowPlan {
    pub colors: [Option<ShadowColor>; SHADOW_COLORS],
    pub composites: Vec<Turn<SHADOW_COLORS>>,
    /// What everything after the shadow composites reads.
    pub fronts: [usize; SHADOW_COLORS],
    /// Buffers whose content stays for the next frame, but ends up in the second copy.
    pub carry: Vec<usize>,
}

/// Everything about the targets that does not depend on their size.
#[derive(Debug, PartialEq)]
pub(super) struct Plan {
    pub buffers: [Option<Buffer>; COLORS],
    /// Buffers with a second copy.
    pub doubled: [bool; COLORS],
    /// Buffers with mip levels.
    pub mipmaps: [bool; COLORS],
    /// The fullscreen programs of each kind, in the order they run.
    pub prepares: Vec<Turn<COLORS>>,
    pub deferred: Vec<Turn<COLORS>>,
    pub composites: Vec<Turn<COLORS>>,
    /// What the solid part of the world reads and draws to, after `prepare`.
    pub early: Fronts,
    /// The same for what comes after `deferred`.
    pub late: Fronts,
    /// What `final` reads.
    pub last: Fronts,
    /// Buffers whose content stays for the next frame, but ends up in the second copy.
    pub carry: Vec<usize>,
    /// The `depthtex` that some program reads.
    pub depths: [bool; DEPTHS],
    /// `None` if the pack has no use for a shadow map.
    pub shadow: Option<ShadowPlan>,
}

/// The `colortex` among the bindings a program reads. For fullscreen programs `texture` is `colortex0`.
pub(super) fn color_reads(textures: &[u32], fullscreen: bool) -> impl Iterator<Item = usize> + '_ {
    (0..COLORS).filter(move |n| {
        colortex_binding(*n as u32).is_some_and(|binding| textures.contains(&binding))
            || fullscreen && *n == 0 && textures.contains(&TEXTURE_BINDING)
    })
}

/// The attachments of `program`, as buffer numbers.
pub(super) fn attachments(program: &CompiledProgram) -> Result<Vec<usize>, String> {
    let name = program.program.name();
    let (kind, count) = if program.program.draws_shadow_colors() {
        ("shadowcolor", SHADOW_COLORS)
    } else {
        ("colortex", COLORS)
    };
    let mut out = Vec::with_capacity(program.draw_buffers.len());
    for buffer in program.draw_buffers.iter().map(|b| usize::from(*b)) {
        if buffer >= count {
            return Err(format!("{name}: there is no {kind}{buffer}"));
        }
        if out.contains(&buffer) {
            return Err(format!("{name}: {kind}{buffer} is drawn to twice"));
        }
        out.push(buffer);
    }
    Ok(out)
}

/// The copies of the buffers while the programs of a frame take their turns.
struct Copies<const N: usize> {
    fronts: [usize; N],
    doubled: [bool; N],
}

impl<const N: usize> Copies<N> {
    const NEW: Self = Self {
        fronts: [0; N],
        doubled: [false; N],
    };

    fn turns(
        &mut self,
        pack: &CompiledPack,
        programs: &[&CompiledProgram],
    ) -> Result<Vec<Turn<N>>, String> {
        let mut turns = Vec::with_capacity(programs.len());
        for program in programs {
            let mut writes = Vec::new();
            for buffer in attachments(program)? {
                self.doubled[buffer] = true;
                writes.push((buffer, 1 - self.fronts[buffer]));
            }
            // Without attachments there is nothing a pass could draw.
            if writes.is_empty() {
                return Err(format!("{}: draws to nothing", program.program.name()));
            }
            let fronts = self.fronts;
            for buffer in 0..N {
                if pack.flips(program, buffer as u8) {
                    self.doubled[buffer] = true;
                    self.fronts[buffer] = 1 - self.fronts[buffer];
                }
            }
            turns.push(Turn {
                fronts,
                writes,
                after: self.fronts,
            });
        }
        Ok(turns)
    }
}

/// The programs of one kind, in the order they run.
pub(super) fn programs(
    pack: &CompiledPack,
    kind: impl Fn(Program) -> bool,
) -> Vec<&CompiledProgram> {
    let programs = pack.programs.iter();
    programs.filter(|program| kind(program.program)).collect()
}

impl Plan {
    /// `gbuffers` are the programs that draw the world.
    pub fn new(
        pack: &CompiledPack,
        gbuffers: &[&CompiledProgram],
        scene_format: wgpu::TextureFormat,
        features: wgpu::Features,
    ) -> Result<Self, String> {
        let prepares = programs(pack, |program| matches!(program, Program::Prepare(_)));
        let deferred = programs(pack, |program| matches!(program, Program::Deferred(_)));
        let composites = programs(pack, |program| matches!(program, Program::Composite(_)));
        let shadow = if pack.uses_shadows() {
            programs(pack, Program::draws_shadow_colors)
        } else {
            Vec::new()
        };
        let drawn = [gbuffers, &prepares, &deferred, &composites];
        let drawn = drawn.into_iter().flatten().copied();
        // The world always goes to colortex0.
        let mut exists = [false; COLORS];
        exists[0] = true;
        for program in drawn.clone() {
            for buffer in attachments(program)? {
                exists[buffer] = true;
            }
        }
        let mut depths = [false; DEPTHS];
        let mut shadow_read = [false; SHADOW_COLORS];
        for program in drawn.chain(pack.program(Program::Final)).chain(shadow) {
            for buffer in color_reads(&program.textures, program.program.is_fullscreen()) {
                exists[buffer] = true;
            }
            for (binding, read) in (DEPTHTEX0_BINDING..).zip(&mut depths) {
                *read |= program.textures.contains(&binding);
            }
            for (binding, read) in (SHADOWCOLOR0_BINDING..).zip(&mut shadow_read) {
                *read |= program.textures.contains(&binding);
            }
        }

        let mut copies = Copies::NEW;
        let prepares = copies.turns(pack, &prepares)?;
        let early = copies.fronts;
        let deferred = copies.turns(pack, &deferred)?;
        let late = copies.fronts;
        let composites = copies.turns(pack, &composites)?;
        let last = copies.fronts;

        let mut buffers = [None; COLORS];
        for (number, buffer) in buffers.iter_mut().enumerate().filter(|(n, _)| exists[*n]) {
            *buffer = Some(Self::buffer(pack, number, scene_format, features));
        }
        let carry = (0..COLORS)
            .filter(|n| last[*n] == 1 && buffers[*n].is_some_and(|buffer| !buffer.clear))
            .collect();
        let shadow = pack
            .uses_shadows()
            .then(|| Self::shadow(pack, shadow_read, features))
            .transpose()?;
        let mipmaps = std::array::from_fn(|n| buffers[n].is_some() && pack.mipmap_enabled[n]);
        Ok(Self {
            buffers,
            doubled: copies.doubled,
            mipmaps,
            prepares,
            deferred,
            composites,
            early,
            late,
            last,
            carry,
            depths,
            shadow,
        })
    }

    fn shadow(
        pack: &CompiledPack,
        read: [bool; SHADOW_COLORS],
        features: wgpu::Features,
    ) -> Result<ShadowPlan, String> {
        let composites = programs(pack, |program| {
            matches!(program, Program::ShadowComposite(_))
        });
        let mut exists = read;
        for program in pack.program(Program::Shadow).iter().chain(&composites) {
            for buffer in attachments(program)? {
                exists[buffer] = true;
            }
        }
        let mut copies = Copies::NEW;
        let composites = copies.turns(pack, &composites)?;
        let colors = std::array::from_fn(|n| {
            exists[n].then(|| {
                let format = pack.shadow.color_format[n].unwrap_or(BufferFormat::DEFAULT);
                ShadowColor {
                    format: texture_format(format, features),
                    alpha: channels(format).contains(wgpu::ColorWrites::ALPHA),
                    doubled: copies.doubled[n],
                }
            })
        });
        let carry = (0..SHADOW_COLORS)
            .filter(|n| copies.fronts[*n] == 1 && !pack.shadow.color_clear[*n])
            .collect();
        Ok(ShadowPlan {
            colors,
            composites,
            fronts: copies.fronts,
            carry,
        })
    }

    fn buffer(
        pack: &CompiledPack,
        number: usize,
        scene_format: wgpu::TextureFormat,
        features: wgpu::Features,
    ) -> Buffer {
        let settings = pack.buffers.get(&(number as u8));
        let asked = settings
            .and_then(|settings| settings.buffer_format())
            .unwrap_or(BufferFormat::DEFAULT);
        if asked.is_integer() {
            log::warn!(
                "shader pack {}: colortex{number} holds half floats and not {}",
                pack.name,
                asked.name()
            );
        }
        let mut format = texture_format(asked, features);
        // With the format of the scene, Mako's own pipelines can draw to it as well.
        if number == 0 && format == wgpu::TextureFormat::Rgba8Unorm {
            format = scene_format;
        }
        Buffer {
            format,
            channels: channels(asked),
            blends: blends(format, features),
            clear: settings.and_then(|s| s.clear).unwrap_or(true),
            clear_color: settings.and_then(|s| s.clear_color),
        }
    }
}

/// How a `shadowcolor` is drawn to, in the same terms as a `colortex`.
pub(super) fn shadow_buffer(color: &ShadowColor, features: wgpu::Features) -> Buffer {
    Buffer {
        format: color.format,
        channels: if color.alpha {
            wgpu::ColorWrites::ALL
        } else {
            wgpu::ColorWrites::COLOR
        },
        blends: blends(color.format, features),
        clear: true,
        clear_color: None,
    }
}

pub(super) fn texture(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::TextureView {
    let texture = create(device, label, size, format, usage, 1);
    texture.create_view(&Default::default())
}

fn create(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
    levels: u32,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: extent(size),
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn extent(size: (u32, u32)) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: size.0,
        height: size.1,
        depth_or_array_layers: 1,
    }
}

pub(super) fn copy(
    encoder: &mut wgpu::CommandEncoder,
    from: &wgpu::TextureView,
    to: &wgpu::TextureView,
    size: (u32, u32),
) {
    encoder.copy_texture_to_texture(
        from.texture().as_image_copy(),
        to.texture().as_image_copy(),
        extent(size),
    );
}

/// What Mako's own pipelines draw to while `colortex0` has another format than they do.
pub(super) struct Work {
    /// `colortex0` as it was before them.
    pub before: wgpu::TextureView,
    pub view: wgpu::TextureView,
}

pub(super) struct Targets {
    pub size: (u32, u32),
    /// To draw to: only the first mip level.
    pub colors: [Option<[wgpu::TextureView; 2]>; COLORS],
    /// To read: all mip levels. The same views as `colors` where there is only one.
    pub sampled: [Option<[wgpu::TextureView; 2]>; COLORS],
    /// What makes the mip levels of each copy, for buffers that have any.
    pub mips: [Option<[MipChain; 2]>; COLORS],
    pub depths: [Option<wgpu::TextureView>; DEPTHS],
    pub work: Option<Work>,
}

impl Targets {
    pub fn new(
        device: &wgpu::Device,
        plan: &Plan,
        mipmaps: &Mipmaps,
        scene_format: wgpu::TextureFormat,
        size: (u32, u32),
    ) -> Self {
        let drawn = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let copied = wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
        let textures: [Option<[wgpu::Texture; 2]>; COLORS] = std::array::from_fn(|n| {
            plan.buffers[n].map(|buffer| {
                let levels = if plan.mipmaps[n] {
                    level_count(size)
                } else {
                    1
                };
                let make =
                    |label| create(device, label, size, buffer.format, drawn | copied, levels);
                let main = make("colortex main");
                let alt = if plan.doubled[n] {
                    make("colortex alt")
                } else {
                    main.clone()
                };
                [main, alt]
            })
        });
        let colors = textures.each_ref().map(|copies| {
            let copies = copies.as_ref()?;
            Some(copies.each_ref().map(|texture| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: 0,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            }))
        });
        let sampled = std::array::from_fn(|n| {
            if !plan.mipmaps[n] {
                return colors[n].clone();
            }
            let copies = textures[n].as_ref()?;
            Some(copies.each_ref().map(|texture| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: 0,
                    mip_level_count: None,
                    ..Default::default()
                })
            }))
        });
        let mips = std::array::from_fn(|n| {
            let [main, alt] = textures[n].as_ref().filter(|_| plan.mipmaps[n])?;
            Some([mipmaps.chain(device, main)?, mipmaps.chain(device, alt)?])
        });
        let depths = std::array::from_fn(|n| {
            plan.depths[n].then(|| {
                let usage = wgpu::TextureUsages::COPY_DST;
                texture(device, "depthtex", size, DEPTH_FORMAT, usage)
            })
        });
        let first = plan.buffers[0].filter(|buffer| buffer.format != scene_format);
        let work = first.map(|buffer| Work {
            before: texture(
                device,
                "colortex0 before",
                size,
                buffer.format,
                wgpu::TextureUsages::COPY_DST,
            ),
            view: texture(device, "colortex0 work", size, scene_format, drawn),
        });
        Self {
            size,
            colors,
            sampled,
            mips,
            depths,
            work,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{pack, program};
    use super::*;

    const SCENE: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

    fn plan(pack: &CompiledPack) -> Result<Plan, String> {
        Plan::new(pack, &[], SCENE, wgpu::Features::empty())
    }

    #[test]
    fn formats_have_a_renderable_and_filterable_match() {
        use wgpu::TextureFormat as F;
        let none = wgpu::Features::empty();
        let packed = wgpu::Features::RG11B10UFLOAT_RENDERABLE;
        let wide = wgpu::Features::FLOAT32_FILTERABLE;
        for (asked, features, expected) in [
            (BufferFormat::R11fG11fB10f, packed, F::Rg11b10Ufloat),
            (BufferFormat::R11fG11fB10f, none, F::Rgba16Float),
            (BufferFormat::Rgba32F, wide, F::Rgba32Float),
            (BufferFormat::Rgba32F, none, F::Rgba16Float),
            (BufferFormat::R32F, none, F::Rgba16Float),
            (BufferFormat::Rgba32Ui, wide, F::Rgba16Float),
            (BufferFormat::Rgb8, none, F::Rgba8Unorm),
            (BufferFormat::Rgb10A2, none, F::Rgb10a2Unorm),
        ] {
            assert_eq!(texture_format(asked, features), expected, "{asked:?}");
        }
        let usable = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        for format in BufferFormat::ALL {
            let made = texture_format(*format, none).guaranteed_format_features(none);
            assert!(made.allowed_usages.contains(usable), "{format:?}");
        }
        assert!(!blends(F::Rgba32Float, wide));
        assert!(blends(
            F::Rgba32Float,
            wide | wgpu::Features::FLOAT32_BLENDABLE
        ));
    }

    #[test]
    fn wider_formats_are_clamped_to_what_the_pack_asked_for() {
        use mako_shaderpack::layout::OutputClamp as C;
        use wgpu::TextureFormat as F;
        let none = wgpu::Features::empty();
        for (asked, made, clamp) in [
            (BufferFormat::Rgba16, F::Rgba16Float, C::Unorm),
            (BufferFormat::R16, F::R16Float, C::Unorm),
            (BufferFormat::Rgba16F, F::Rgba16Float, C::None),
            (BufferFormat::Rgba32F, F::Rgba16Float, C::None),
            (BufferFormat::Rgba8Snorm, F::Rgba16Float, C::Snorm),
            (BufferFormat::Rg16Snorm, F::Rg16Float, C::Snorm),
            (BufferFormat::R11fG11fB10f, F::Rgba16Float, C::NonNegative),
            (BufferFormat::Rgb9E5, F::Rgba16Float, C::NonNegative),
            (BufferFormat::Rgba8I, F::Rgba16Float, C::None),
            (BufferFormat::R32Ui, F::Rgba16Float, C::None),
            (BufferFormat::Rgb10A2Ui, F::Rgba16Float, C::None),
        ] {
            assert_eq!(texture_format(asked, none), made, "{asked:?}");
            assert_eq!(asked.output_clamp(), clamp, "{asked:?}");
        }
        // Only signed floats and integers may reach a float texture as they are.
        let normalized = [F::Rgba8Unorm, F::R8Unorm, F::Rg8Unorm, F::Rgb10a2Unorm];
        for asked in BufferFormat::ALL {
            let made = texture_format(*asked, none);
            let free = asked.output_clamp() == C::None;
            let any_value = asked.is_integer()
                || asked.name().ends_with("16F")
                || asked.name().ends_with("32F");
            assert_eq!(free, any_value, "{asked:?}");
            assert!(!normalized.contains(&made) || asked.output_clamp() == C::Unorm);
        }
    }

    #[test]
    fn formats_have_the_channels_of_their_names() {
        use wgpu::ColorWrites as W;
        for (format, expected) in [
            (BufferFormat::R8, W::RED),
            (BufferFormat::R32F, W::RED),
            (BufferFormat::Rg16F, W::RED | W::GREEN),
            (BufferFormat::Rgb8, W::COLOR),
            (BufferFormat::R3G3B2, W::COLOR),
            (BufferFormat::Rgb565, W::COLOR),
            (BufferFormat::R11fG11fB10f, W::COLOR),
            (BufferFormat::Rgb9E5, W::COLOR),
            (BufferFormat::Rgb5A1, W::ALL),
            (BufferFormat::Rgb10A2, W::ALL),
            (BufferFormat::Rgba16F, W::ALL),
        ] {
            assert_eq!(channels(format), expected, "{format:?}");
        }
    }

    #[test]
    fn packs_choose_their_blending() {
        let mut properties = PackProperties::default();
        let usual = Some(wgpu::BlendState::ALPHA_BLENDING);
        let water = Program::Gbuffers("gbuffers_water");
        properties
            .blend
            .insert(("gbuffers_water".into(), Some(3)), BlendOverride::Off);
        properties.blend.insert(
            ("composite".into(), None),
            BlendOverride::Factors {
                src: BlendFactor::SrcAlpha,
                dst: BlendFactor::One,
                src_alpha: BlendFactor::Zero,
                dst_alpha: BlendFactor::OneMinusSrcColor,
            },
        );
        assert_eq!(blend_state(&properties, water, 0, usual), usual);
        assert_eq!(blend_state(&properties, water, 3, usual), None);
        let made = blend_state(&properties, Program::Composite(0), 12, None);
        assert_eq!(
            made.map(|made| (made.color.dst_factor, made.alpha.dst_factor)),
            Some((wgpu::BlendFactor::One, wgpu::BlendFactor::OneMinusSrc))
        );
    }

    #[test]
    fn every_stage_goes_on_with_what_the_last_one_wrote() -> Result<(), String> {
        let made = pack(vec![
            program(Program::Prepare(0), &[4], &[]),
            program(Program::Deferred(0), &[0, 9], &[8]),
            program(Program::Deferred(1), &[0], &[0]),
            program(Program::Composite(0), &[0], &[0, 19]),
            program(Program::Final, &[0], &[0]),
        ]);
        let water = program(Program::Gbuffers("gbuffers_water"), &[0, 4], &[]);
        let plan = Plan::new(&made, &[&water], SCENE, wgpu::Features::empty())?;
        let at = |fronts: &Fronts| (fronts[0], fronts[4], fronts[9]);
        assert_eq!(at(&plan.early), (0, 1, 0));
        assert_eq!(at(&plan.late), (0, 1, 1));
        assert_eq!(at(&plan.last), (1, 1, 1));
        assert_eq!(plan.deferred[0].writes, [(0, 1), (9, 1)]);
        assert_eq!(plan.deferred[1].writes, [(0, 0)]);
        assert_eq!(plan.depths, [true, false, false]);
        let exist: Vec<usize> = (0..COLORS).filter(|n| plan.buffers[*n].is_some()).collect();
        assert_eq!(exist, [0, 4, 9]);
        assert!(plan.shadow.is_none());
        Ok(())
    }

    #[test]
    fn shadow_buffers_are_only_there_for_packs_that_read_them() -> Result<(), String> {
        let shadow = || program(Program::Shadow, &[0], &[]);
        let unread = pack(vec![shadow(), program(Program::Final, &[0], &[0])]);
        assert!(plan(&unread)?.shadow.is_none());
        let mut read = pack(vec![
            shadow(),
            program(Program::ShadowComposite(0), &[1], &[26, 28]),
            program(Program::Final, &[0], &[27, 29]),
        ]);
        read.shadow.color_format[1] = Some(BufferFormat::Rgb16F);
        read.shadow.color_clear[1] = false;
        let made = plan(&read)?.shadow.ok_or("no shadow map")?;
        assert_eq!(made.fronts, [0, 1]);
        assert_eq!(made.carry, [1]);
        assert_eq!(made.composites[0].writes, [(1, 1)]);
        let color = |format, alpha, doubled| {
            Some(ShadowColor {
                format,
                alpha,
                doubled,
            })
        };
        assert_eq!(
            made.colors,
            [
                color(wgpu::TextureFormat::Rgba8Unorm, true, false),
                color(wgpu::TextureFormat::Rgba16Float, false, true)
            ]
        );
        Ok(())
    }

    #[test]
    fn composites_take_turns_with_two_copies() -> Result<(), String> {
        let mut made = pack(vec![
            program(Program::Composite(0), &[2], &[0]),
            program(Program::Composite(1), &[2, 0], &[2]),
            program(Program::Composite(2), &[2], &[0, 2]),
            program(Program::Final, &[0], &[0, 2, 9]),
        ]);
        made.properties
            .flips
            .insert(("composite1".into(), 2), false);
        let settings = made.buffers.entry(2).or_default();
        settings.format = Some("RGBA16F".into());
        settings.clear = Some(false);
        let plan = plan(&made)?;
        let turn = |n: usize| {
            let turn = &plan.composites[n];
            (turn.fronts[0], turn.fronts[2], turn.writes.clone())
        };
        assert_eq!(turn(0), (0, 0, vec![(2, 1)]));
        // Does not flip colortex2, so the next pass reads and writes the same copies.
        assert_eq!(turn(1), (0, 1, vec![(2, 0), (0, 1)]));
        assert_eq!(turn(2), (1, 1, vec![(2, 0)]));
        assert_eq!((plan.last[0], plan.last[2]), (1, 0));
        assert_eq!(plan.carry, Vec::<usize>::new());
        assert_eq!(plan.doubled[..3], [true, false, true]);
        assert_eq!(plan.depths, [false, true, false]);
        let formats: Vec<_> = plan.buffers.iter().map(|b| b.map(|b| b.format)).collect();
        let expected = [Some(SCENE), None, Some(wgpu::TextureFormat::Rgba16Float)];
        assert_eq!(formats[..3], expected);
        Ok(())
    }

    #[test]
    fn what_stays_for_the_next_frame_is_carried_over() -> Result<(), String> {
        let mut made = pack(vec![
            program(Program::Composite(0), &[3, 4], &[0]),
            program(Program::Final, &[0], &[3]),
        ]);
        made.buffers.entry(3).or_default().clear = Some(false);
        let plan = plan(&made)?;
        assert_eq!(plan.carry, [3]);
        Ok(())
    }

    #[test]
    fn a_buffer_cannot_be_drawn_to_twice() {
        let twice = pack(vec![program(Program::Composite(0), &[1, 1], &[0])]);
        let missing = pack(vec![program(Program::Composite(0), &[16], &[0])]);
        for (pack, end) in [
            (twice, "colortex1 is drawn to twice"),
            (missing, "no colortex16"),
        ] {
            assert!(plan(&pack).is_err_and(|error| error.ends_with(end)));
        }
    }

    #[test]
    fn buffers_are_cleared_like_in_optifine() {
        let mut buffer = Buffer {
            format: SCENE,
            channels: wgpu::ColorWrites::ALL,
            blends: true,
            clear: true,
            clear_color: None,
        };
        let fog = [0.25, 0.5, 0.75];
        let value = |buffer: &Buffer, n| {
            let color = buffer.clear_value(n, fog);
            [color.r, color.g, color.b, color.a]
        };
        assert_eq!(value(&buffer, 0), [0.25, 0.5, 0.75, 1.0]);
        assert_eq!(value(&buffer, 1), [1.0; 4]);
        assert_eq!(value(&buffer, 5), [0.0; 4]);
        buffer.clear_color = Some([0.5, 0.0, 0.0, 0.0]);
        buffer.channels = wgpu::ColorWrites::COLOR;
        assert_eq!(value(&buffer, 0), [0.5, 0.0, 0.0, 1.0]);
    }
}
