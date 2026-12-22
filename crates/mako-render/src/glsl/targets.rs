//! The `colortex` and `depthtex` textures of a pack: their formats, and which of the two copies of each
//! `colortex` a program reads and writes.

use mako_shaderpack::layout::{COLORTEX_COUNT, DEPTHTEX_COUNT, DEPTHTEX0_BINDING};
use mako_shaderpack::{CompiledPack, CompiledProgram, Program};

pub(super) const COLORS: usize = COLORTEX_COUNT as usize;
pub(super) const DEPTHS: usize = DEPTHTEX_COUNT as usize;
pub(super) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// How one `colortex` is stored.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Buffer {
    pub format: wgpu::TextureFormat,
    /// Formats without alpha read as 1 there, so nothing may write it.
    pub alpha: bool,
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
        wgpu::Color {
            r: f64::from(r),
            g: f64::from(g),
            b: f64::from(b),
            a: if self.alpha { f64::from(a) } else { 1.0 },
        }
    }

    pub fn write_mask(&self) -> wgpu::ColorWrites {
        if self.alpha {
            wgpu::ColorWrites::ALL
        } else {
            wgpu::ColorWrites::COLOR
        }
    }
}

/// The texture format for one of OpenGL's, and whether it has alpha. 32 bit floats become 16 bit ones, as those
/// can be filtered and blended everywhere. `None` for what is not known.
fn texture_format(name: &str, packed_float: bool) -> Option<(wgpu::TextureFormat, bool)> {
    use wgpu::TextureFormat as F;
    Some(match name {
        "RGBA" | "RGBA8" | "RGBA2" | "RGBA4" | "RGB5_A1" => (F::Rgba8Unorm, true),
        "RGB" | "RGB8" | "R3_G3_B2" | "RGB565" => (F::Rgba8Unorm, false),
        "R8" => (F::R8Unorm, true),
        "RG8" => (F::Rg8Unorm, true),
        "RGB10_A2" => (F::Rgb10a2Unorm, true),
        "R11F_G11F_B10F" if packed_float => (F::Rg11b10Ufloat, true),
        "R11F_G11F_B10F" | "RGB9_E5" => (F::Rgba16Float, false),
        "R16" | "R16F" | "R32F" | "R8_SNORM" | "R16_SNORM" => (F::R16Float, true),
        "RG16" | "RG16F" | "RG32F" | "RG8_SNORM" | "RG16_SNORM" => (F::Rg16Float, true),
        "RGB16" | "RGB16F" | "RGB32F" | "RGB8_SNORM" | "RGB16_SNORM" => (F::Rgba16Float, false),
        "RGBA16" | "RGBA16F" | "RGBA32F" | "RGBA8_SNORM" | "RGBA16_SNORM" => (F::Rgba16Float, true),
        _ => return None,
    })
}

/// What a fullscreen program reads and writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Turn {
    /// Which copy of each buffer it reads.
    pub fronts: [usize; COLORS],
    /// The buffer and the copy of each attachment.
    pub writes: Vec<(usize, usize)>,
}

/// Everything about the targets that does not depend on their size.
#[derive(Debug, PartialEq)]
pub(super) struct Plan {
    pub buffers: [Option<Buffer>; COLORS],
    /// Buffers with a second copy.
    pub doubled: [bool; COLORS],
    /// In the order of the composites; then what `final` reads.
    pub composites: Vec<Turn>,
    pub last: Turn,
    /// Buffers whose content stays for the next frame, but ends up in the second copy.
    pub carry: Vec<usize>,
    /// The `depthtex` that some program reads.
    pub depths: [bool; DEPTHS],
}

fn reads(program: &CompiledProgram) -> impl Iterator<Item = usize> + '_ {
    let colors = program.textures.iter().map(|binding| *binding as usize);
    colors.filter(|binding| *binding < COLORS)
}

/// The attachments of `program`, as buffer numbers.
pub(super) fn attachments(program: &CompiledProgram) -> Result<Vec<usize>, String> {
    let name = program.program.name();
    let mut out = Vec::with_capacity(program.draw_buffers.len());
    for buffer in program.draw_buffers.iter().map(|b| usize::from(*b)) {
        if buffer >= COLORS {
            return Err(format!("{name}: there is no colortex{buffer}"));
        }
        if out.contains(&buffer) {
            return Err(format!("{name}: colortex{buffer} is drawn to twice"));
        }
        out.push(buffer);
    }
    Ok(out)
}

impl Plan {
    /// `gbuffers` are the programs that draw the world.
    pub fn new(
        pack: &CompiledPack,
        gbuffers: &[&CompiledProgram],
        scene_format: wgpu::TextureFormat,
        packed_float: bool,
    ) -> Result<Self, String> {
        let composites: Vec<&CompiledProgram> = pack
            .programs
            .iter()
            .filter(|program| matches!(program.program, Program::Composite(_)))
            .collect();
        let last = pack.program(Program::Final);
        let used = gbuffers.iter().chain(&composites).copied();
        // The world always goes to colortex0.
        let mut exists = [false; COLORS];
        exists[0] = true;
        for program in used.clone() {
            for buffer in attachments(program)? {
                exists[buffer] = true;
            }
        }
        let mut depths = [false; DEPTHS];
        for program in used.chain(last) {
            for buffer in reads(program) {
                exists[buffer] = true;
            }
            for (depth, read) in depths.iter_mut().enumerate() {
                let binding = DEPTHTEX0_BINDING + depth as u32;
                *read |= program.textures.contains(&binding);
            }
        }

        let mut fronts = [0; COLORS];
        let mut doubled = [false; COLORS];
        let mut turns = Vec::with_capacity(composites.len());
        for program in &composites {
            let mut writes = Vec::new();
            for buffer in attachments(program)? {
                doubled[buffer] = true;
                writes.push((buffer, 1 - fronts[buffer]));
            }
            turns.push(Turn { fronts, writes });
            for buffer in (0..COLORS).filter(|buffer| exists[*buffer]) {
                if pack.flips(program, buffer as u8) {
                    doubled[buffer] = true;
                    fronts[buffer] = 1 - fronts[buffer];
                }
            }
        }

        let mut buffers = [None; COLORS];
        for (number, buffer) in buffers.iter_mut().enumerate().filter(|(n, _)| exists[*n]) {
            *buffer = Some(Self::buffer(pack, number, scene_format, packed_float));
        }
        let carry = (0..COLORS)
            .filter(|n| fronts[*n] == 1 && buffers[*n].is_some_and(|buffer| !buffer.clear))
            .collect();
        Ok(Self {
            buffers,
            doubled,
            composites: turns,
            last: Turn {
                fronts,
                writes: Vec::new(),
            },
            carry,
            depths,
        })
    }

    fn buffer(
        pack: &CompiledPack,
        number: usize,
        scene_format: wgpu::TextureFormat,
        packed_float: bool,
    ) -> Buffer {
        let settings = pack.buffers.get(&(number as u8));
        let name = settings.and_then(|settings| settings.format.as_deref());
        let name = name.unwrap_or("RGBA");
        let (mut format, alpha) = texture_format(name, packed_float).unwrap_or_else(|| {
            log::warn!(
                "shader pack {}: colortex{number} has the unknown format {name}, using RGBA8",
                pack.name
            );
            (wgpu::TextureFormat::Rgba8Unorm, true)
        });
        // With the format of the scene, Mako's own pipelines can draw to it as well.
        if number == 0 && format == wgpu::TextureFormat::Rgba8Unorm {
            format = scene_format;
        }
        Buffer {
            format,
            alpha,
            clear: settings.and_then(|s| s.clear).unwrap_or(true),
            clear_color: settings.and_then(|s| s.clear_color),
        }
    }
}

pub(super) fn texture(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: extent(size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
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
    pub colors: [Option<[wgpu::TextureView; 2]>; COLORS],
    pub depths: [Option<wgpu::TextureView>; DEPTHS],
    pub work: Option<Work>,
}

impl Targets {
    pub fn new(
        device: &wgpu::Device,
        plan: &Plan,
        scene_format: wgpu::TextureFormat,
        size: (u32, u32),
    ) -> Self {
        let drawn = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let copied = wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
        let colors = std::array::from_fn(|n| {
            plan.buffers[n].map(|buffer| {
                let make = |label| texture(device, label, size, buffer.format, drawn | copied);
                let main = make("colortex main");
                let alt = if plan.doubled[n] {
                    make("colortex alt")
                } else {
                    main.clone()
                };
                [main, alt]
            })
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
        Plan::new(pack, &[], SCENE, false)
    }

    #[test]
    fn formats_have_a_renderable_and_filterable_match() {
        use wgpu::TextureFormat as F;
        let float = |on| texture_format("R11F_G11F_B10F", on);
        assert_eq!(float(true), Some((F::Rg11b10Ufloat, true)));
        assert_eq!(float(false), Some((F::Rgba16Float, false)));
        assert_eq!(texture_format("RGB8", true), Some((F::Rgba8Unorm, false)));
        assert_eq!(
            texture_format("RGBA32F", true),
            Some((F::Rgba16Float, true))
        );
        assert_eq!(texture_format("RGBA32UI", true), None);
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
        assert_eq!((plan.last.fronts[0], plan.last.fronts[2]), (1, 0));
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
        let missing = pack(vec![program(Program::Composite(0), &[9], &[0])]);
        for (pack, end) in [
            (twice, "colortex1 is drawn to twice"),
            (missing, "no colortex9"),
        ] {
            assert!(plan(&pack).is_err_and(|error| error.ends_with(end)));
        }
    }

    #[test]
    fn buffers_are_cleared_like_in_optifine() {
        let mut buffer = Buffer {
            format: SCENE,
            alpha: true,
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
        buffer.alpha = false;
        assert_eq!(value(&buffer, 0), [0.5, 0.0, 0.0, 1.0]);
        assert_eq!(buffer.write_mask(), wgpu::ColorWrites::COLOR);
    }
}
