//! The settings of an OptiFine shader pack, as the player edits them. They are saved in the packs folder as
//! `<pack>.txt`, and [`mako_render::shader_pack::open`] builds the pack with what is in there.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use mako_shaderpack::layout::{OptionValues, Screen};
use mako_shaderpack::{
    CompileOptions, Profile, Properties, ShaderPack, changed_options, save_option_values,
};

pub use mako_shaderpack::layout::ScreenEntry;
pub use mako_shaderpack::{Language, OptionDef, OptionKind};

use mako_render::shader_pack::{self, OpenPack, ShaderPackError};

/// OptiFine's own number of columns.
const COLUMNS: usize = 2;

/// How often pack options were saved, by any menu (the 1.21.11 game has its own). The loader makes the pack
/// again when this moves, so programs made with options from before are never used again.
#[cfg(not(test))]
static SAVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(not(test))]
fn saved() {
    SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(test))]
pub(crate) fn saves() -> u64 {
    SAVES.load(std::sync::atomic::Ordering::Relaxed)
}

// Per test thread, so that tests running side by side do not reload each other's packs.
#[cfg(test)]
thread_local! {
    static SAVES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn saved() {
    SAVES.with(|saves| saves.set(saves.get() + 1));
}

#[cfg(test)]
pub(crate) fn saves() -> u64 {
    SAVES.with(std::cell::Cell::get)
}

/// The place `step` steps from `current`, going around at the ends. From nowhere it is the first or the last.
fn step_from(current: Option<usize>, step: i8, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    match current {
        Some(current) => (current as isize + isize::from(step)).rem_euclid(len as isize) as usize,
        None if step < 0 => len - 1,
        None => 0,
    }
}

#[derive(Debug, Clone)]
pub struct PackOptions {
    pack: ShaderPack,
    /// What the player chose, without the pack's defaults.
    values: OptionValues,
    saved: OptionValues,
    /// Depends on `values`: `shaders.properties` can ask for options with `#ifdef`.
    properties: Properties,
    /// The profile chosen last, for when several come to the same values.
    picked: Option<String>,
}

impl PackOptions {
    /// Reads the pack and its saved values. `None` if this kind of pack has no options.
    pub fn open(dir: &Path, name: &str) -> Result<Option<Self>, ShaderPackError> {
        let (pack, values) = match shader_pack::open(dir, name)? {
            OpenPack::Wgsl(_) => return Ok(None),
            OpenPack::Glsl { pack, options } => (*pack, options.options),
        };
        let mut this = Self {
            pack,
            saved: values.clone(),
            values,
            properties: Properties::default(),
            picked: None,
        };
        this.properties = this.read_properties()?;
        Ok(Some(this))
    }

    fn read_properties(&self) -> Result<Properties, mako_shaderpack::ShaderPackError> {
        self.pack.properties(&CompileOptions {
            options: self.values.clone(),
            ..CompileOptions::default()
        })
    }

    /// Takes new values. Returns whether they are different.
    fn change(&mut self, values: &OptionValues) -> bool {
        let values = changed_options(self.pack.options(), values);
        if values == self.values {
            return false;
        }
        self.values = values;
        match self.read_properties() {
            Ok(properties) => self.properties = properties,
            // Building the pack reports it to the player.
            Err(error) => log::warn!("{error}"),
        }
        true
    }

    pub fn name(&self) -> &str {
        self.pack.name()
    }

    /// Whether there is anything to choose.
    pub fn is_empty(&self) -> bool {
        self.pack.options().is_empty() && self.profiles().is_empty()
    }

    /// The options, by name.
    pub fn defs(&self) -> &BTreeMap<String, OptionDef> {
        self.pack.options()
    }

    pub fn language(&self, code: &str) -> Language {
        self.pack.language(code)
    }

    /// The chosen values, without those that are the pack's defaults.
    #[cfg(test)]
    pub fn overrides(&self) -> &OptionValues {
        &self.values
    }

    /// The current value of an option the pack has.
    pub fn value(&self, option: &str) -> Option<&str> {
        let default = &self.pack.options().get(option)?.default;
        Some(self.values.get(option).unwrap_or(default))
    }

    /// The place of the current value in the option's list.
    pub fn value_index(&self, option: &str) -> Option<usize> {
        let current = self.value(option)?;
        let values = &self.pack.options().get(option)?.values;
        values.iter().position(|value| value == current)
    }

    pub fn is_slider(&self, option: &str) -> bool {
        self.properties
            .pack
            .sliders
            .iter()
            .any(|name| name == option)
    }

    /// Whether there are changes that [`PackOptions::save`] has not written.
    pub fn unsaved(&self) -> bool {
        self.values != self.saved
    }

    /// Chooses one of the values an option has. Returns whether that changed anything.
    pub fn set(&mut self, option: &str, value: &str) -> bool {
        let def = self.pack.options().get(option);
        if !def.is_some_and(|def| def.values.iter().any(|known| known == value)) {
            return false;
        }
        let mut values = self.values.clone();
        values.insert(option.to_owned(), value.to_owned());
        self.change(&values)
    }

    /// Chooses the value at a place in the option's list.
    pub fn set_index(&mut self, option: &str, index: usize) -> bool {
        let def = self.pack.options().get(option);
        let value = def.and_then(|def| def.values.get(index)).cloned();
        value.is_some_and(|value| self.set(option, &value))
    }

    /// Goes to another value of the option, around at the ends.
    pub fn step(&mut self, option: &str, step: i8) -> bool {
        let count = self
            .pack
            .options()
            .get(option)
            .map_or(0, |def| def.values.len());
        let index = step_from(self.value_index(option), step, count);
        self.set_index(option, index)
    }

    /// In the order the pack has them.
    pub fn profiles(&self) -> &[String] {
        &self.properties.profile_order
    }

    fn amounts_to(&self, profile: &Profile) -> bool {
        let mut known = profile
            .options
            .iter()
            .filter_map(|(option, value)| Some((self.value(option)?, value)))
            .peekable();
        known.peek().is_some() && known.all(|(current, value)| current == value)
    }

    /// The profile chosen last, if nothing it sets was changed since.
    fn picked(&self) -> Option<(&str, &Profile)> {
        let (name, profile) = self
            .properties
            .profiles
            .get_key_value(self.picked.as_deref()?)?;
        self.amounts_to(profile).then_some((name.as_str(), profile))
    }

    /// The profile the values amount to. `None` if the player changed something it sets.
    pub fn profile(&self) -> Option<&str> {
        let current = self
            .properties
            .current_profile(self.pack.options(), &self.values)?;
        // The pack is built with `current`, so another name is only right if it does the same.
        let disabled = |name: &str| Some(&self.properties.profiles.get(name)?.disabled_programs);
        match self.picked() {
            Some((name, _)) if disabled(name) == disabled(current) => Some(name),
            _ => Some(current),
        }
    }

    /// Takes the values of a profile. Options that only other profiles set go back to their defaults, those that no
    /// profile sets stay. Returns whether the pack has the profile.
    pub fn apply_profile(&mut self, name: &str) -> bool {
        let profiles = &self.properties.profiles;
        let Some(profile) = profiles.get(name) else {
            return false;
        };
        let mut values = self.values.clone();
        values.retain(|option, _| {
            !profiles
                .values()
                .any(|profile| profile.options.contains_key(option))
        });
        values.extend(profile.options.clone());
        self.picked = Some(name.to_owned());
        self.change(&values);
        true
    }

    /// Goes to another profile, around at the ends.
    pub fn step_profile(&mut self, step: i8) -> bool {
        let current = self.picked().map(|(name, _)| name);
        let current = current.or_else(|| self.profile());
        let order = self.profiles();
        let at = order.iter().position(|name| Some(name.as_str()) == current);
        let next = order.get(step_from(at, step, order.len())).cloned();
        next.is_some_and(|next| self.apply_profile(&next))
    }

    /// Goes back to the pack's defaults.
    pub fn reset(&mut self) {
        self.picked = None;
        self.change(&OptionValues::new());
    }

    /// Goes back to the pack's default for one option. Returns whether that changed anything.
    pub fn reset_option(&mut self, name: &str) -> bool {
        let mut values = self.values.clone();
        values.remove(name).is_some() && self.change(&values)
    }

    /// Goes back to the values saved last.
    pub fn discard(&mut self) {
        let saved = self.saved.clone();
        self.change(&saved);
    }

    /// Writes the values to `<pack>.txt` in the packs folder.
    pub fn save(&mut self, dir: &Path) -> std::io::Result<()> {
        save_option_values(dir, self.pack.name(), &self.values)?;
        self.saved = self.values.clone();
        saved();
        Ok(())
    }

    fn screen(&self, name: Option<&str>) -> Option<&Screen> {
        let pack = &self.properties.pack;
        match name {
            Some(name) => pack.screens.get(name),
            None => pack.main_screen.as_ref(),
        }
    }

    pub fn has_screen(&self, name: &str) -> bool {
        self.screen(Some(name)).is_some()
    }

    /// How many columns a screen has; `None` is the main one.
    pub fn columns(&self, screen: Option<&str>) -> usize {
        let columns = self.screen(screen).and_then(|screen| screen.columns);
        columns.map_or(COLUMNS, |columns| columns.max(1) as usize)
    }

    /// What is on a screen, with the options that `*` stands for in its place. `None` is the main screen; a pack
    /// that does not describe it gets one with everything. Options the pack does not have are left out.
    pub fn entries(&self, screen: Option<&str>) -> Vec<ScreenEntry> {
        let everything = [ScreenEntry::Profile, ScreenEntry::Rest];
        let listed = match (self.screen(screen), screen) {
            (Some(screen), _) => screen.entries.as_slice(),
            (None, None) => &everything,
            (None, Some(_)) => &[],
        };
        let mut entries = Vec::with_capacity(listed.len());
        for entry in listed {
            match entry {
                ScreenEntry::Rest => entries.extend(self.rest()),
                ScreenEntry::Option(name) if !self.pack.options().contains_key(name) => {}
                ScreenEntry::Screen(name) if !self.has_screen(name) => {}
                ScreenEntry::Profile if self.profiles().is_empty() => {}
                entry => entries.push(entry.clone()),
            }
        }
        entries
    }

    /// The options that are on no screen.
    fn rest(&self) -> impl Iterator<Item = ScreenEntry> {
        let pack = &self.properties.pack;
        let shown: BTreeSet<&str> = pack
            .main_screen
            .iter()
            .chain(pack.screens.values())
            .flat_map(|screen| &screen.entries)
            .filter_map(|entry| match entry {
                ScreenEntry::Option(name) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        self.pack
            .options()
            .keys()
            .filter(move |name| !shown.contains(name.as_str()))
            .map(|name| ScreenEntry::Option(name.clone()))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const FINAL: &str = "#define SIZE 2 // [1 2 4]\n#define BLOOM\n//#define GLOW\n\
        const float sunPathRotation = 0.0; // [-10.0 0.0 10.0]\n#define LOOSE 1 // [1 2]\n\
        void main() { gl_FragColor = vec4(SIZE); }";
    const PROPERTIES: &str = "profile.LOW=SIZE=1 !BLOOM\nprofile.MEDIUM=SIZE=2 BLOOM\n\
        profile.HIGH=profile.MEDIUM SIZE=4 GLOW\nsliders=SIZE\n\
        screen=<profile> <empty> SIZE [LIGHT] [MISSING] NOTHING *\nscreen.LIGHT=BLOOM GLOW\n\
        screen.LIGHT.columns=1\n#ifdef GLOW\nscreen.EXTRA=GLOW\n#endif\n";

    fn packs(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (file, text) in files {
            let path = dir.path().join("glow/shaders").join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    fn full() -> (tempfile::TempDir, PackOptions) {
        let dir = packs(&[("final.fsh", FINAL), ("shaders.properties", PROPERTIES)]);
        let options = PackOptions::open(dir.path(), "glow").unwrap().unwrap();
        (dir, options)
    }

    #[test]
    fn values_are_saved_next_to_the_pack_and_read_again() {
        let (dir, mut options) = full();
        assert!(options.set("SIZE", "4") && options.step("GLOW", 1));
        assert!(options.unsaved());
        options.save(dir.path()).unwrap();
        assert!(!options.unsaved());
        let file = dir.path().join("glow.txt");
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text, "GLOW=true\nSIZE=4\n");
        let mut again = PackOptions::open(dir.path(), "glow").unwrap().unwrap();
        assert_eq!(again.overrides(), options.overrides());
        assert!(!again.unsaved());
        // The build takes the same ones.
        let OpenPack::Glsl { options: built, .. } = shader_pack::open(dir.path(), "glow").unwrap()
        else {
            panic!("not GLSL")
        };
        assert_eq!(&built.options, options.overrides());

        again.reset();
        assert!(again.unsaved() && again.overrides().is_empty());
        again.save(dir.path()).unwrap();
        let reset = PackOptions::open(dir.path(), "glow").unwrap().unwrap();
        assert_eq!(reset.value("SIZE"), Some("2"));
    }

    #[test]
    fn one_option_goes_back_to_its_default() {
        let (dir, mut options) = full();
        assert!(!options.reset_option("SIZE") && !options.reset_option("NOPE"));
        assert!(options.set("SIZE", "4") && options.set("GLOW", "true"));
        assert!(options.has_screen("EXTRA"));
        assert!(options.reset_option("GLOW"));
        assert!(!options.has_screen("EXTRA"), "the screens follow");
        assert_eq!(options.value("GLOW"), Some("false"));
        assert_eq!(options.value("SIZE"), Some("4"), "the others stay");
        assert!(options.unsaved());
        assert!(options.reset_option("SIZE"));
        assert!(!options.unsaved(), "nothing was saved either");

        options.set("SIZE", "4");
        options.save(dir.path()).unwrap();
        assert!(options.reset_option("SIZE") && options.unsaved());
        let text = std::fs::read_to_string(dir.path().join("glow.txt")).unwrap();
        assert_eq!(text, "SIZE=4\n", "only saving writes the file");
    }

    #[test]
    fn discard_goes_back_to_what_was_saved() {
        let (dir, mut options) = full();
        options.set("SIZE", "4");
        options.save(dir.path()).unwrap();
        options.set("SIZE", "1");
        options.set("GLOW", "true");
        assert!(options.unsaved() && options.has_screen("EXTRA"));
        options.discard();
        assert!(!options.unsaved() && !options.has_screen("EXTRA"));
        assert_eq!(options.value("SIZE"), Some("4"));
        assert_eq!(options.value("GLOW"), Some("false"));

        options.reset();
        assert!(options.unsaved());
        options.discard();
        assert_eq!(options.value("SIZE"), Some("4"));
        let text = std::fs::read_to_string(dir.path().join("glow.txt")).unwrap();
        assert_eq!(text, "SIZE=4\n");
    }

    #[test]
    fn names_that_leave_the_folder_are_refused() {
        let (dir, _) = full();
        let inner = dir.path().join("inner");
        std::fs::create_dir(&inner).unwrap();
        for name in ["../glow", "..", "a/b", "a\\b", ""] {
            let opened = PackOptions::open(&inner, name);
            assert!(matches!(opened, Err(ShaderPackError::BadName)), "{name:?}");
        }
    }

    #[test]
    fn only_listed_values_are_taken() {
        let (_dir, mut options) = full();
        for (option, value) in [("SIZE", "3"), ("SIZE", "2"), ("NOPE", "1"), ("BLOOM", "1")] {
            assert!(!options.set(option, value), "{option}={value}");
        }
        assert!(options.overrides().is_empty());
        assert!(options.step("SIZE", -1));
        assert_eq!(options.value("SIZE"), Some("1"));
        assert!(options.step("SIZE", -1), "it goes around");
        assert_eq!(options.value_index("SIZE"), Some(2));
        assert!(options.is_slider("SIZE") && !options.is_slider("BLOOM"));
    }

    #[test]
    fn profiles_switch_and_become_custom() {
        let (_dir, mut options) = full();
        assert_eq!(options.profiles(), ["LOW", "MEDIUM", "HIGH"]);
        assert_eq!(options.profile(), Some("MEDIUM"));
        assert!(options.set("LOOSE", "2"));
        assert_eq!(options.profile(), Some("MEDIUM"), "no profile sets it");
        assert!(options.step_profile(1));
        assert_eq!(options.profile(), Some("HIGH"));
        assert_eq!(options.value("GLOW"), Some("true"));
        // MEDIUM says nothing about GLOW, so it has to go off again.
        assert!(options.apply_profile("MEDIUM"));
        assert_eq!(options.profile(), Some("MEDIUM"));
        assert_eq!(options.value("GLOW"), Some("false"));
        assert_eq!(options.value("LOOSE"), Some("2"), "it is the player's");
        assert!(options.set("BLOOM", "false"));
        assert_eq!(options.profile(), None);
        assert!(options.step_profile(1));
        assert_eq!(options.profile(), Some("LOW"));
        assert!(options.step_profile(-1));
        assert_eq!(options.profile(), Some("HIGH"));
        assert!(!options.apply_profile("NOPE"));
    }

    #[test]
    fn profiles_with_the_same_values_do_not_stop_the_selector() {
        let properties = "profile.A=SIZE=1\nprofile.B=SIZE=1\nprofile.C=SIZE=4";
        let dir = packs(&[("final.fsh", FINAL), ("shaders.properties", properties)]);
        let mut options = PackOptions::open(dir.path(), "glow").unwrap().unwrap();
        let mut seen = Vec::new();
        for _ in 0..4 {
            options.step_profile(1);
            seen.push(options.profile().unwrap().to_owned());
        }
        assert_eq!(seen, ["A", "B", "C", "A"]);
    }

    #[test]
    fn screens_list_what_the_pack_has() {
        let (_dir, mut options) = full();
        let option = |name: &str| ScreenEntry::Option(name.into());
        assert_eq!(
            options.entries(None),
            [
                ScreenEntry::Profile,
                ScreenEntry::Empty,
                option("SIZE"),
                ScreenEntry::Screen("LIGHT".into()),
                option("LOOSE"),
                option("sunPathRotation"),
            ]
        );
        assert_eq!(options.columns(None), 2);
        let light = Some("LIGHT");
        assert_eq!(options.entries(light), [option("BLOOM"), option("GLOW")]);
        assert_eq!(options.columns(light), 1);
        assert!(options.entries(Some("NOPE")).is_empty());
        assert!(!options.has_screen("EXTRA"));
        options.set("GLOW", "true");
        assert!(options.has_screen("EXTRA"), "the file asks for the option");
    }

    #[test]
    fn packs_without_screens_show_everything() {
        let dir = packs(&[("final.fsh", FINAL)]);
        let options = PackOptions::open(dir.path(), "glow").unwrap().unwrap();
        assert_eq!(options.entries(None).len(), 5);
        assert!(!options.is_empty());
        let dir = packs(&[("final.fsh", "void main() { gl_FragColor = vec4(1.0); }")]);
        let options = PackOptions::open(dir.path(), "glow").unwrap().unwrap();
        assert!(options.is_empty() && options.entries(None).is_empty());
    }
}
