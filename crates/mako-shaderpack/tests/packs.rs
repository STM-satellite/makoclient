//! Original GPL-3.0-only fixtures; no installed packs or GPU required.
use mako_shaderpack::{
    CompileOptions, CompiledPack, OptionKind, Program, ShaderPack, SourceErrorKind,
    layout::{self, BlendOverride, BufferFormat, ScreenEntry},
    load,
};
use std::error::Error;
use std::path::Path;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

fn fixture(name: &str) -> Result<ShaderPack> {
    Ok(load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/packs"),
        name,
    )?)
}

fn checked(
    pack: &ShaderPack,
    options: &CompileOptions,
    expected: &[Program],
) -> Result<CompiledPack> {
    let name = pack.name();
    let pack = pack.compile(options)?;
    assert_eq!(
        pack.programs.iter().map(|p| p.program).collect::<Vec<_>>(),
        expected,
        "{name}"
    );
    for program in &pack.programs {
        let what = format!("{name}: {}", program.program.name());
        assert!(
            program.warnings.is_empty(),
            "{what}: {:?}",
            program.warnings
        );
        assert_eq!(program.outputs.len(), program.draw_buffers.len(), "{what}");
        for (wgsl, entry) in [
            (&program.vertex_wgsl, layout::VERTEX_ENTRY),
            (&program.fragment_wgsl, layout::FRAGMENT_ENTRY),
        ] {
            // The renderer reads the text again, so it has to be valid on its own.
            let module = naga::front::wgsl::parse_str(wgsl)
                .map_err(|error| format!("{what}: {}", error.emit_to_string(wgsl)))?;
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .map_err(|error| format!("{what}: {}", error.emit_to_string(wgsl)))?;
            assert_eq!(module.entry_points.len(), 1, "{what}");
            assert_eq!(module.entry_points[0].name, entry, "{what}");
        }
    }
    Ok(pack)
}

#[test]
fn terrain_and_post_processing() -> Result {
    let source = fixture("copper")?;
    let pack = checked(
        &source,
        &CompileOptions::default(),
        &[
            Program::Shadow,
            Program::Gbuffers("gbuffers_terrain"),
            Program::Deferred(0),
            Program::Composite(0),
            Program::Composite(1),
            Program::Final,
        ],
    )?;
    let terrain = pack.gbuffers("gbuffers_water").ok_or("no water fallback")?;
    assert_eq!(terrain.program, Program::Gbuffers("gbuffers_terrain"));
    assert_eq!(terrain.draw_buffers, [0, 2]);
    assert!(terrain.vertex_inputs.contains(&layout::vertex::ENTITY));
    assert_eq!(pack.block_ids.get("minecraft:flowing_water"), Some(42));
    assert_eq!(pack.shadow.resolution, 1024);
    assert_eq!(pack.shadow.distance, 72.0);
    assert_eq!(
        pack.buffers[&2].buffer_format(),
        Some(BufferFormat::Rgba16F)
    );
    assert_eq!(pack.buffers[&2].clear, Some(false));
    let pass = pack.program(Program::Composite(0)).ok_or("no composite")?;
    assert_eq!(pass.draw_buffers, [3, 1]);
    assert!(pack.flips(pass, 3));
    assert!(!pack.flips(pass, 1));
    let props = &pack.properties;
    assert_eq!(
        props.pack.blend("gbuffers_terrain", 2),
        Some(BlendOverride::Off)
    );
    // Alpha tests are preserved as raw properties, not renderer state.
    assert_eq!(props.entries["alphaTest.gbuffers_terrain"], "GREATER 0.125");
    assert_eq!(props.custom.len(), 2);
    assert_eq!(props.custom[0].slot, None);
    assert_eq!(props.custom[1].name, "exposure");
    assert_eq!(props.custom[1].slot, Some(0));
    assert_eq!(props.custom[1].expression, "1.0 - wet * 0.25");
    assert_eq!(pack.custom_textures.len(), 2);
    for (binding, path) in [
        (layout::NORMALS_BINDING, "tile_n.png"),
        (layout::SPECULAR_BINDING, "tile_s.png"),
    ] {
        let texture = &pack.custom_textures[terrain.custom_textures[&binding]];
        assert_eq!(texture.path, path);
        assert_eq!(texture.blur, binding == layout::NORMALS_BINDING);
    }
    Ok(())
}

#[test]
fn profiles_change_the_programs_and_included_code() -> Result {
    let source = fixture("prism")?;
    let defs = source.options();
    assert_eq!(defs["LEVEL"].kind, OptionKind::Value);
    assert_eq!(defs["LEVEL"].values, ["0", "1", "2"]);
    assert_eq!(defs["LEVEL"].default, "1");
    assert_eq!(defs["TINT"].kind, OptionKind::Toggle);
    assert_eq!(defs["TINT"].default, "true");
    assert_eq!(defs["GAIN"].kind, OptionKind::Const);
    let lang = source.language("fr_FR");
    assert_eq!(lang.option_name("LEVEL"), Some("Niveau"));
    assert_eq!(lang.profile_name("LOW"), Some("Economy"));
    let both = [Program::Composite(0), Program::Final];
    let normal = checked(&source, &CompileOptions::default(), &both)?;
    let props = &normal.properties;
    assert_eq!(props.profile_order, ["LOW", "HIGH"]);
    assert_eq!(props.pack.sliders, ["LEVEL", "GAIN"]);
    let main = props.pack.main_screen.as_ref().ok_or("no screen")?;
    assert_eq!(
        main.entries,
        [ScreenEntry::Profile, ScreenEntry::Screen("COLOR".into())]
    );
    assert_eq!(props.pack.screens["COLOR"].columns, Some(1));
    assert_eq!(props.pack.program_enabled["composite"], "TINT");
    let profile = |name: &str| CompileOptions {
        options: props.profiles[name].options.clone(),
        ..Default::default()
    };
    assert_eq!(profile("LOW").options["TINT"], "false");
    assert_eq!(profile("HIGH").options["LEVEL"], "2");
    let low = checked(&source, &profile("LOW"), &[Program::Final])?;
    let high = checked(&source, &profile("HIGH"), &both)?;
    assert_eq!(low.properties.pack.vignette, Some(false));
    assert_eq!(high.properties.pack.vignette, Some(true));
    assert_ne!(
        normal.programs[1].fragment_wgsl,
        low.programs[0].fragment_wgsl
    );
    assert_ne!(
        normal.programs[1].fragment_wgsl,
        high.programs[1].fragment_wgsl
    );
    Ok(())
}

#[test]
fn dimension_overrides_keep_root_passes() -> Result {
    let source = fixture("horizons")?;
    assert_eq!(source.dimensions(), [-1, 1].into());
    for (dimension, target) in [(None, 0), (Some(-1), 1), (Some(1), 2)] {
        let options = CompileOptions {
            dimension,
            ..Default::default()
        };
        let pack = checked(
            &source,
            &options,
            &[Program::Gbuffers("gbuffers_basic"), Program::Final],
        )?;
        assert_eq!(pack.programs[0].draw_buffers, [target]);
    }
    Ok(())
}

#[test]
fn broken_packs_report_original_source_locations() -> Result {
    use SourceErrorKind::*;
    for (name, kind, file, line) in [
        ("syntax", Parse, "final.fsh", 3),
        ("missing", Include, "final.fsh", 2),
        ("cycle", IncludeCycle, "b.glsl", 1),
        ("bad-properties", Preprocess, "shaders.properties", 2),
    ] {
        let result = fixture(name)?.compile(&CompileOptions::default());
        let error = result.err().ok_or_else(|| format!("{name} compiled"))?;
        let source = error.source_error().ok_or("not a source error")?;
        assert_eq!(
            (
                source.pack.as_str(),
                source.kind,
                source.file.as_str(),
                source.line
            ),
            (name, kind, file, Some(line)),
            "{error}"
        );
    }
    Ok(())
}
