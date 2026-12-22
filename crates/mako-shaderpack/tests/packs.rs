//! Runs the packs in the player's own folder through the translator, if they are there.

use std::error::Error;
use std::path::PathBuf;

use mako_shaderpack::{CompileOptions, CompiledPack, Program, SourceErrorKind, layout, load};

const VALID: [&str; 10] = [
    "diag-00-orientation",
    "diag-01-depth",
    "diag-02-gbuffer",
    "diag-03-entity-ids",
    "diag-04-pingpong",
    "diag-05-preprocessor",
    "diag-06-fallback",
    "diag-08-uniforms",
    "diag-09-fog-water",
    "mako-pvp-clean",
];

/// The packs folder, if `pack` is in it.
fn packs_with(pack: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = PathBuf::from(home).join(".config/mako-client/shaderpacks");
    let found = dir.join(pack).is_dir();
    if !found {
        eprintln!("skipped: {pack} is not installed");
    }
    found.then_some(dir)
}

fn compile(pack: &str) -> Result<Option<CompiledPack>, Box<dyn Error>> {
    let Some(dir) = packs_with(pack) else {
        return Ok(None);
    };
    let options = CompileOptions::from_env(&dir);
    Ok(Some(load(&dir, pack)?.compile(&options)?))
}

#[test]
fn valid_packs_translate() -> Result<(), Box<dyn Error>> {
    for name in VALID {
        let Some(pack) = compile(name)? else { continue };
        assert!(pack.program(Program::Final).is_some(), "{name}");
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
    }
    Ok(())
}

#[test]
fn packs_keep_their_settings() -> Result<(), Box<dyn Error>> {
    if let Some(pack) = compile("diag-02-gbuffer")? {
        let terrain = pack.gbuffers("gbuffers_terrain").ok_or("no terrain")?;
        assert_eq!(terrain.draw_buffers, [0, 1, 2]);
    }
    if let Some(pack) = compile("diag-03-entity-ids")? {
        assert_eq!(pack.block_ids.get("minecraft:flowing_water"), Some(10002));
        let water = pack.gbuffers("gbuffers_water").ok_or("no water")?;
        assert_eq!(water.program, Program::Gbuffers("gbuffers_terrain"));
        assert!(water.vertex_inputs.contains(&layout::vertex::ENTITY));
    }
    if let Some(pack) = compile("diag-04-pingpong")? {
        let first = pack.program(Program::Composite(0)).ok_or("no composite")?;
        let second = pack.program(Program::Composite(1)).ok_or("no composite1")?;
        assert_eq!(
            (&first.draw_buffers[..], &second.draw_buffers[..]),
            (&[1, 2][..], &[1][..])
        );
        assert!(pack.flips(first, 2) && pack.flips(second, 1) && !pack.flips(second, 2));
    }
    if let Some(dir) = packs_with("diag-05-preprocessor") {
        let pack = load(&dir, "diag-05-preprocessor")?;
        let mut options = CompileOptions::default();
        assert_eq!(pack.options()["TINT_STRENGTH"].default, "0.75");
        assert_eq!(pack.options()["ENABLE_BORDER"].default, "true");
        let normal = pack.compile(&options)?;
        options.options = pack.properties(&options)?.profiles["LOW"].options.clone();
        let low = pack.compile(&options)?;
        assert_ne!(
            normal.programs[0].fragment_wgsl,
            low.programs[0].fragment_wgsl
        );
    }
    Ok(())
}

#[test]
fn a_broken_pack_says_where() -> Result<(), Box<dyn Error>> {
    let Some(dir) = packs_with("diag-07-error") else {
        return Ok(());
    };
    let result = load(&dir, "diag-07-error")?.compile(&CompileOptions::default());
    let error = result.err().ok_or("the broken pack compiled")?;
    let source = error.source_error().ok_or("not a source error")?;
    assert_eq!((source.file.as_str(), source.line), ("final.fsh", Some(10)));
    assert_eq!(source.kind, SourceErrorKind::Parse);
    assert!(
        error
            .to_string()
            .starts_with("diag-07-error: final.fsh:10: "),
        "{error}"
    );
    Ok(())
}
