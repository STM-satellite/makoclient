use std::path::PathBuf;
use std::sync::Arc;

use mako_mods::shader_pack::{self, ProgramSet};

/// The picked shader pack, read from disk once until it changes or is reloaded.
#[derive(Default)]
pub(crate) struct ShaderPacks {
    pack: Option<String>,
    programs: Option<Arc<ProgramSet>>,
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
        dir: impl FnOnce() -> Option<PathBuf>,
    ) -> Option<&Arc<ProgramSet>> {
        if self.pack.as_deref() != pack {
            self.reload();
            self.pack = pack.map(str::to_owned);
            if let (Some(name), Some(dir)) = (pack, dir()) {
                match shader_pack::load(&dir, name) {
                    Ok(programs) => {
                        log::info!("shader pack {} {}", programs.name, programs.version);
                        self.programs = Some(Arc::new(programs));
                    }
                    Err(error) => {
                        log::error!("cannot load shader pack {name}: {error}");
                        self.error = Some(error.to_string());
                    }
                }
            }
        }
        self.programs.as_ref()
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
        assert!(packs.select(Some("glow"), folder).is_none());
        assert!(packs.error().is_some());
        std::fs::write(
            dir.path().join("glow/mako_pack.toml"),
            "name = \"Glow\"\nversion = \"1\"\nformat = \"wgsl\"\npasses = [\"final\"]",
        )
        .unwrap();
        assert!(packs.select(Some("glow"), folder).is_none());
        packs.reload();
        let first = packs.select(Some("glow"), folder).unwrap().clone();
        assert_eq!(packs.error(), None);
        assert!(Arc::ptr_eq(
            &first,
            packs.select(Some("glow"), folder).unwrap()
        ));
        packs.reload();
        assert!(!Arc::ptr_eq(
            &first,
            packs.select(Some("glow"), folder).unwrap()
        ));
        assert!(packs.select(None, folder).is_none());
    }
}
