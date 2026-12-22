use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use mako_mods::shader_pack::{self, OpenPack, ProgramSet};

/// The programs for one dimension, or why there are none.
type Made = Result<Arc<ProgramSet>, String>;

/// The picked shader pack, read from disk once until it changes or is reloaded.
#[derive(Default)]
pub(crate) struct ShaderPacks {
    pack: Option<String>,
    opened: Option<OpenPack>,
    /// By the pack's variant for the dimension, so that coming back to one does not translate it again.
    made: BTreeMap<Option<i32>, Made>,
    error: Option<String>,
}

impl ShaderPacks {
    pub(crate) fn reload(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn select(
        &mut self,
        pack: Option<&str>,
        dimension: i32,
        dir: impl FnOnce() -> Option<PathBuf>,
    ) -> Option<&Arc<ProgramSet>> {
        if self.pack.as_deref() != pack {
            self.reload();
            self.pack = pack.map(str::to_owned);
            if let (Some(name), Some(dir)) = (pack, dir()) {
                match shader_pack::open(&dir, name) {
                    Ok(opened) => self.opened = Some(opened),
                    Err(error) => {
                        log::error!("cannot load shader pack {name}: {error}");
                        self.error = Some(error.to_string());
                    }
                }
            }
        }
        let opened = self.opened.as_ref()?;
        let variant = opened.variant(dimension);
        let made = self.made.entry(variant).or_insert_with(|| {
            let made = opened.programs(variant).map(Arc::new);
            match &made {
                Ok(programs) => log::info!(
                    "shader pack {} {}, dimension {dimension}",
                    programs.name,
                    programs.version
                ),
                Err(error) => log::error!("cannot translate the shader pack: {error}"),
            }
            made.map_err(|error| error.to_string())
        });
        if self.error.as_ref() != made.as_ref().err() {
            self.error = made.as_ref().err().cloned();
        }
        made.as_ref().ok()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_is_read_once_until_it_is_reloaded() {
        let dir = tempfile::tempdir().unwrap();
        let shaders = dir.path().join("glow/shaders");
        std::fs::create_dir_all(&shaders).unwrap();
        std::fs::write(shaders.join("final.wgsl"), "// one").unwrap();
        let folder = || Some(dir.path().to_path_buf());
        let mut packs = ShaderPacks::default();
        assert!(packs.select(Some("glow"), 0, folder).is_none());
        assert!(packs.error().is_some());
        std::fs::write(
            dir.path().join("glow/mako_pack.toml"),
            "name = \"Glow\"\nversion = \"1\"\nformat = \"wgsl\"\npasses = [\"final\"]",
        )
        .unwrap();
        assert!(packs.select(Some("glow"), 0, folder).is_none());
        packs.reload();
        let first = packs.select(Some("glow"), 0, folder).unwrap().clone();
        assert_eq!(packs.error(), None);
        assert!(Arc::ptr_eq(
            &first,
            packs.select(Some("glow"), 0, folder).unwrap()
        ));
        packs.reload();
        assert!(!Arc::ptr_eq(
            &first,
            packs.select(Some("glow"), 0, folder).unwrap()
        ));
        assert!(packs.select(None, 0, folder).is_none());
    }

    #[test]
    fn a_reload_takes_the_saved_options() {
        let dir = tempfile::tempdir().unwrap();
        let shaders = dir.path().join("glow/shaders");
        std::fs::create_dir_all(&shaders).unwrap();
        let main = "#define RED 0.25 // [0.25 0.75]\nvoid main() { gl_FragColor = vec4(RED); }";
        std::fs::write(shaders.join("final.fsh"), main).unwrap();
        let folder = || Some(dir.path().to_path_buf());
        let mut packs = ShaderPacks::default();
        let has = |packs: &mut ShaderPacks, text: &str| {
            let programs = packs.select(Some("glow"), 0, folder).unwrap();
            let glsl = programs.glsl.as_ref().unwrap();
            glsl.programs[0].fragment_wgsl.contains(text)
        };
        assert!(has(&mut packs, "0.25"));
        std::fs::write(dir.path().join("glow.txt"), "RED=0.75").unwrap();
        assert!(has(&mut packs, "0.25"));
        packs.reload();
        assert!(has(&mut packs, "0.75"));
    }

    #[test]
    fn each_dimension_keeps_its_programs() {
        let dir = tempfile::tempdir().unwrap();
        let shaders = dir.path().join("worlds/shaders");
        std::fs::create_dir_all(shaders.join("world-1")).unwrap();
        let main = "void main() { gl_FragColor = vec4(1.0); }";
        std::fs::write(shaders.join("final.fsh"), main).unwrap();
        std::fs::write(shaders.join("world-1/final.fsh"), "broken").unwrap();
        let folder = || Some(dir.path().to_path_buf());
        let mut packs = ShaderPacks::default();
        let overworld = packs.select(Some("worlds"), 0, folder).unwrap().clone();
        assert!(packs.select(Some("worlds"), -1, folder).is_none());
        assert!(packs.error().is_some());
        // The End has no programs of its own, so nothing is built again.
        for dimension in [1, 0] {
            let programs = packs.select(Some("worlds"), dimension, folder).unwrap();
            assert!(Arc::ptr_eq(&overworld, programs));
            assert_eq!(packs.error(), None);
        }
    }
}
