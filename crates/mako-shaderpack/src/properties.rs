//! `shaders.properties` and `block.properties`.

use std::collections::{BTreeMap, HashMap};

use crate::budget::{MAX_PROFILE_BYTES, MAX_PROFILE_ENTRIES, MAX_PROFILES};
use crate::files::resolve;
use crate::layout::{
    BlendFactor, BlendOverride, COLORTEX_TOTAL, CUSTOM_UNIFORM_SLOTS, CustomEntry,
    CustomUniformSlot, CustomUniformType, OptionValues, PackProperties, Screen, ScreenEntry,
};
use crate::options::{OptionDef, OptionKind};
use crate::pack::Program;
use crate::translate::texture_binding;

/// How many profiles one profile can bring in, counting repeats.
const MAX_PROFILE_PARTS: usize = 256;
const MAX_NESTING: usize = 64;

/// `colortexN` or one of its old names.
pub(crate) fn color_target(name: &str) -> Option<u8> {
    let index = match name {
        "gcolor" => 0,
        "gdepth" => 1,
        "gnormal" => 2,
        "composite" => 3,
        "gaux1" => 4,
        "gaux2" => 5,
        "gaux3" => 6,
        "gaux4" => 7,
        _ => {
            let digits = name.strip_prefix("colortex")?;
            let plain = digits.chars().all(|c| c.is_ascii_digit());
            let plain = plain && (digits.len() == 1 || !digits.starts_with('0'));
            digits.parse().ok().filter(|_| plain)?
        }
    };
    (u32::from(index) < COLORTEX_TOTAL).then_some(index)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    /// Option values, in the form [`crate::CompileOptions::options`] takes.
    pub options: BTreeMap<String, String>,
    pub disabled_programs: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Properties {
    /// Everything in the file, including what nothing here understands.
    pub entries: BTreeMap<String, String>,
    pub profiles: BTreeMap<String, Profile>,
    /// The names of the profiles in the order of the file, which is how players go through them.
    pub profile_order: Vec<String>,
    /// `flip.<program>.<buffer>`, by program and `colortex` number.
    pub flips: BTreeMap<(String, u8), bool>,
    /// What else the file says about the settings screen and the renderer.
    pub pack: PackProperties,
    /// The `uniform.<type>.<name>` and `variable.<type>.<name>` lines, in the order of the file.
    pub custom: Vec<CustomEntry>,
    /// The `texture.<stage>.<sampler>` lines: a path below `shaders/` by binding, whether the file exists or not.
    pub(crate) textures: BTreeMap<(TextureStage, u32), String>,
    /// What went over a limit of the whole pack, which makes the file an error.
    pub(crate) too_large: Option<String>,
}

/// The programs that a `texture.` line is for. Later ones go first where several cover a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TextureStage {
    /// For `texture.noise`.
    Any,
    Gbuffers,
    Shadow,
    ShadowComposite,
    Prepare,
    Deferred,
    Composite,
    Only(Program),
}

impl TextureStage {
    /// Names that are a stage and also a program mean the stage.
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "gbuffers" => Self::Gbuffers,
            "shadow" => Self::Shadow,
            "shadowcomp" => Self::ShadowComposite,
            "prepare" => Self::Prepare,
            "deferred" => Self::Deferred,
            "composite" => Self::Composite,
            _ => Self::Only(Program::parse(name)?),
        })
    }

    fn covers(self, program: Program) -> bool {
        match self {
            Self::Any => true,
            Self::Gbuffers => matches!(program, Program::Gbuffers(_) | Program::Shadow),
            Self::Shadow => matches!(program, Program::Shadow | Program::ShadowComposite(_)),
            Self::ShadowComposite => matches!(program, Program::ShadowComposite(_)),
            Self::Prepare => matches!(program, Program::Prepare(_)),
            Self::Deferred => matches!(program, Program::Deferred(_)),
            Self::Composite => matches!(program, Program::Composite(_) | Program::Final),
            Self::Only(only) => program == only,
        }
    }
}

/// What a `texture.` line says, or why it is left out. `target` is the key without `texture.`.
fn texture_entry(target: &str, value: &str) -> Result<((TextureStage, u32), String), &'static str> {
    let (stage, sampler) = if target == "noise" {
        (TextureStage::Any, "noisetex")
    } else {
        let (stage, sampler) = target.split_once('.').ok_or("there is no sampler")?;
        let stage = TextureStage::parse(stage).ok_or("the stage is unknown")?;
        (stage, sampler)
    };
    let binding = texture_binding(sampler).ok_or("the sampler is unknown")?;
    let png = value.to_ascii_lowercase().ends_with(".png") && !value.contains(char::is_whitespace);
    let path = resolve("", value).filter(|_| png);
    let path = path.ok_or("only PNG files in the pack are supported")?;
    Ok(((stage, binding), path))
}

fn pairs(lines: &[String]) -> impl Iterator<Item = (&str, &str)> {
    lines
        .iter()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
}

/// What resolving the profiles may cost together. See [`MAX_PROFILE_ENTRIES`].
#[derive(Debug, Default)]
struct ProfileBudget {
    words: usize,
    bytes: usize,
    out: bool,
}

/// Puts one profile together from its own words and those of the profiles it names. Until the end it only
/// points into the text of `shaders.properties`, which every profile shares.
struct ProfileReader<'a, 'b> {
    entries: &'a BTreeMap<String, String>,
    /// The profiles we are in, so none contains itself.
    path: Vec<&'a str>,
    parts: usize,
    options: BTreeMap<&'a str, &'a str>,
    /// Disabled programs, with when they were added, so the order stays that of the words.
    disabled: HashMap<&'a str, usize>,
    added: usize,
    budget: &'b mut ProfileBudget,
}

impl<'a> ProfileReader<'a, '_> {
    fn read(
        entries: &'a BTreeMap<String, String>,
        name: &'a str,
        budget: &mut ProfileBudget,
    ) -> Profile {
        let mut this = ProfileReader {
            entries,
            path: Vec::new(),
            parts: 0,
            options: BTreeMap::new(),
            disabled: HashMap::new(),
            added: 0,
            budget,
        };
        this.add(name);
        let mut disabled: Vec<(&str, usize)> = this.disabled.into_iter().collect();
        disabled.sort_unstable_by_key(|(_, added)| *added);
        let options = this.options.into_iter();
        let profile = Profile {
            options: options
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect(),
            disabled_programs: disabled
                .into_iter()
                .map(|(program, _)| program.to_owned())
                .collect(),
        };
        let bytes = profile
            .options
            .iter()
            .map(|(name, value)| name.len() + value.len());
        let bytes = bytes.chain(profile.disabled_programs.iter().map(String::len));
        this.budget.bytes = this.budget.bytes.saturating_add(bytes.sum());
        if this.budget.bytes > MAX_PROFILE_BYTES {
            this.budget.out = true;
        }
        profile
    }

    fn add(&mut self, name: &'a str) {
        let Some(text) = self.entries.get(&format!("profile.{name}")) else {
            return;
        };
        if self.path.contains(&name) || self.parts >= MAX_PROFILE_PARTS {
            return;
        }
        self.parts += 1;
        self.path.push(name);
        for word in text.split_whitespace() {
            if self.budget.words >= MAX_PROFILE_ENTRIES {
                self.budget.out = true;
                break;
            }
            self.budget.words += 1;
            self.word(word);
        }
        self.path.pop();
    }

    fn word(&mut self, word: &'a str) {
        if let Some(other) = word.strip_prefix("profile.") {
            self.add(other);
        } else if let Some(program) = word.strip_prefix("!program.") {
            if !self.disabled.contains_key(program) {
                self.disabled.insert(program, self.added);
                self.added += 1;
            }
        } else if let Some(program) = word.strip_prefix("program.") {
            self.disabled.remove(program);
        } else {
            let (name, value) = match word.split_once(['=', ':']) {
                Some(pair) => pair,
                None => match word.strip_prefix('!') {
                    Some(name) => (name, "false"),
                    None => (word, "true"),
                },
            };
            self.options.insert(name, value);
        }
    }
}

fn screen_entry(word: &str) -> ScreenEntry {
    let screen = word
        .strip_prefix('[')
        .and_then(|word| word.strip_suffix(']'));
    match (word, screen) {
        (_, Some(screen)) => ScreenEntry::Screen(screen.to_owned()),
        ("<profile>", _) => ScreenEntry::Profile,
        ("<empty>", _) => ScreenEntry::Empty,
        ("*", _) => ScreenEntry::Rest,
        _ => ScreenEntry::Option(word.to_owned()),
    }
}

/// `off`, or the factors for the color and then those for alpha, which can be left out.
fn blend_override(text: &str) -> Option<BlendOverride> {
    if text.eq_ignore_ascii_case("off") {
        return Some(BlendOverride::Off);
    }
    let factors: Option<Vec<_>> = text.split_whitespace().map(BlendFactor::parse).collect();
    let (src, dst, src_alpha, dst_alpha) = match *factors?.as_slice() {
        [src, dst] => (src, dst, src, dst),
        [src, dst, src_alpha, dst_alpha] => (src, dst, src_alpha, dst_alpha),
        _ => return None,
    };
    Some(BlendOverride::Factors {
        src,
        dst,
        src_alpha,
        dst_alpha,
    })
}

/// `<program>` or `<program>.<buffer>`
fn blend_target(text: &str) -> Option<(String, Option<u8>)> {
    let Some((program, buffer)) = text.split_once('.') else {
        return Some((text.to_owned(), None));
    };
    Some((program.to_owned(), Some(color_target(buffer)?)))
}

fn pack_properties(entries: &BTreeMap<String, String>) -> PackProperties {
    let mut pack = PackProperties::default();
    let screen = |key: &str, text: &str| Screen {
        entries: text.split_whitespace().map(screen_entry).collect(),
        columns: entries
            .get(&format!("{key}.columns"))
            .and_then(|columns| columns.parse().ok()),
    };
    for (key, value) in entries {
        if key == "screen" {
            pack.main_screen = Some(screen(key, value));
        } else if let Some(name) = key.strip_prefix("screen.") {
            if name != "columns" && !name.ends_with(".columns") {
                pack.screens.insert(name.to_owned(), screen(key, value));
            }
        } else if key == "sliders" {
            pack.sliders = value.split_whitespace().map(str::to_owned).collect();
        } else if let Some(rest) = key.strip_prefix("program.") {
            if let Some(name) = rest.strip_suffix(".enabled") {
                pack.program_enabled.insert(name.to_owned(), value.clone());
            }
        } else if let Some(rest) = key.strip_prefix("blend.") {
            match blend_target(rest).zip(blend_override(value)) {
                Some((target, blend)) => {
                    pack.blend.insert(target, blend);
                }
                None => log::warn!("shaders.properties: cannot understand {key}={value}"),
            }
        } else {
            let field = match key.as_str() {
                "vignette" => &mut pack.vignette,
                "underwaterOverlay" => &mut pack.underwater_overlay,
                "weather" => &mut pack.weather,
                "oldLighting" => &mut pack.old_lighting,
                "oldHandLight" => &mut pack.old_hand_light,
                "separateAo" => &mut pack.separate_ao,
                "shadowTerrain" => &mut pack.shadow_terrain,
                "shadowTranslucent" => &mut pack.shadow_translucent,
                "shadowEntities" => &mut pack.shadow_entities,
                "shadowBlockEntities" => &mut pack.shadow_block_entities,
                "entityShadow" => &mut pack.entity_shadow,
                _ => continue,
            };
            *field = value.parse().ok();
        }
    }
    pack
}

fn is_identifier(name: &str) -> bool {
    !name.starts_with(|c: char| c.is_ascii_digit())
        && !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A name that comes again stays in its place, but the last line counts.
fn custom_entries(lines: &[String]) -> Vec<CustomEntry> {
    // With whether it is a uniform.
    let mut found: Vec<(bool, CustomEntry)> = Vec::new();
    let mut places = BTreeMap::new();
    for (key, value) in pairs(lines) {
        let (uniform, rest) = match key.split_once('.') {
            Some(("uniform", rest)) => (true, rest),
            Some(("variable", rest)) => (false, rest),
            _ => continue,
        };
        let declared = rest
            .split_once('.')
            .filter(|(_, name)| is_identifier(name))
            .and_then(|(ty, name)| Some((CustomUniformType::parse(ty)?, name)));
        let Some((ty, name)) = declared else {
            log::warn!("shaders.properties: cannot understand {key}");
            continue;
        };
        let entry = CustomEntry {
            name: name.to_owned(),
            ty,
            slot: None,
            expression: value.to_owned(),
        };
        let place = *places.entry(name).or_insert(found.len());
        match found.get_mut(place) {
            Some(known) => *known = (uniform, entry),
            None => found.push((uniform, entry)),
        }
    }
    let mut slots = 0..CUSTOM_UNIFORM_SLOTS;
    let entries = found.into_iter().map(|(uniform, mut entry)| {
        if uniform {
            entry.slot = slots.next();
            if entry.slot.is_none() {
                log::warn!(
                    "shaders.properties: no room for the uniform {}, there can be {CUSTOM_UNIFORM_SLOTS}",
                    entry.name
                );
            }
        }
        entry
    });
    entries.collect()
}

fn current<'a>(def: &'a OptionDef, values: &'a OptionValues) -> &'a str {
    values.get(&def.name).unwrap_or(&def.default)
}

/// The conditions of `program.<name>.enabled`.
struct Condition<'a> {
    rest: &'a str,
    depth: usize,
    defs: &'a BTreeMap<String, OptionDef>,
    values: &'a OptionValues,
}

impl Condition<'_> {
    fn eat(&mut self, text: &str) -> bool {
        let rest = self.rest.trim_start().strip_prefix(text);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn any(&mut self) -> Result<bool, String> {
        let mut value = self.all()?;
        while self.eat("||") {
            value |= self.all()?;
        }
        Ok(value)
    }

    fn all(&mut self) -> Result<bool, String> {
        let mut value = self.one()?;
        while self.eat("&&") {
            value &= self.one()?;
        }
        Ok(value)
    }

    fn one(&mut self) -> Result<bool, String> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return Err("it is nested too deeply".to_owned());
        }
        let value = if self.eat("!") {
            !self.one()?
        } else if self.eat("(") {
            let value = self.any()?;
            if !self.eat(")") {
                return Err("a \")\" is missing".to_owned());
            }
            value
        } else {
            self.name()?
        };
        self.depth -= 1;
        Ok(value)
    }

    fn name(&mut self) -> Result<bool, String> {
        let text = self.rest.trim_start();
        let Some((name, rest)) = crate::options::word(text) else {
            // The rest of the line can be long; enough of it to find the place.
            let shown: String = text.chars().take(20).collect();
            return Err(format!("expected an option at \"{shown}\""));
        };
        self.rest = rest;
        if let Ok(value) = name.parse() {
            return Ok(value);
        }
        let Some(def) = self.defs.get(name) else {
            return Err(format!("there is no option {name}"));
        };
        let value = current(def, self.values);
        Ok(match def.kind {
            OptionKind::Toggle => value == "true",
            OptionKind::Value | OptionKind::Const => !matches!(value, "false" | "0"),
        })
    }
}

impl Properties {
    pub(crate) fn parse(lines: &[String]) -> Self {
        let mut this = Self::default();
        for (key, value) in pairs(lines) {
            let known = this.entries.insert(key.to_owned(), value.to_owned());
            if let Some(name) = key.strip_prefix("profile.")
                && known.is_none()
            {
                this.profile_order.push(name.to_owned());
            }
            let flip = key
                .strip_prefix("flip.")
                .and_then(|rest| rest.split_once('.'))
                .and_then(|(program, buffer)| Some((program, color_target(buffer)?)))
                .zip(value.parse().ok());
            if let Some(((program, buffer), flip)) = flip {
                this.flips.insert((program.to_owned(), buffer), flip);
            }
            if let Some(target) = key.strip_prefix("texture.") {
                match texture_entry(target, value) {
                    Ok((place, path)) => {
                        this.textures.insert(place, path);
                    }
                    Err(problem) => log::warn!("shaders.properties: {key}={value}: {problem}"),
                }
            }
        }
        let mut budget = ProfileBudget::default();
        if this.profile_order.len() > MAX_PROFILES {
            this.too_large = Some(format!("the list of profiles (more than {MAX_PROFILES})"));
        }
        let names = this
            .entries
            .keys()
            .filter_map(|key| key.strip_prefix("profile."));
        for name in names.take(MAX_PROFILES) {
            let profile = ProfileReader::read(&this.entries, name, &mut budget);
            if budget.out {
                this.too_large = Some(
                    "the size of the profiles once the profiles they include are written out"
                        .into(),
                );
                this.profiles.clear();
                break;
            }
            this.profiles.insert(name.to_owned(), profile);
        }
        this.pack = pack_properties(&this.entries);
        this.custom = custom_entries(lines);
        this
    }

    /// The pictures a program reads instead of its usual textures: paths below `shaders/`, by binding.
    pub(crate) fn textures_for(&self, program: Program) -> BTreeMap<u32, &str> {
        let covering = self
            .textures
            .iter()
            .filter(|((stage, _), _)| stage.covers(program));
        // In order, so the more specific ones replace the others.
        covering
            .map(|((_, binding), path)| (*binding, path.as_str()))
            .collect()
    }

    /// The pack's own uniforms that have a place in the uniform block.
    pub fn custom_slots(&self) -> Vec<CustomUniformSlot> {
        let entries = self.custom.iter();
        entries
            .filter_map(|entry| {
                Some(CustomUniformSlot {
                    name: entry.name.clone(),
                    ty: entry.ty,
                    slot: entry.slot?,
                })
            })
            .collect()
    }

    /// What `program.<program>.enabled` comes to; `None` if the pack does not have it. A condition nobody
    /// understands counts as true.
    pub fn program_enabled(
        &self,
        program: &str,
        defs: &BTreeMap<String, OptionDef>,
        values: &OptionValues,
    ) -> Option<bool> {
        let text = self.pack.program_enabled.get(program)?;
        let mut condition = Condition {
            rest: text,
            depth: 0,
            defs,
            values,
        };
        let result = condition.any().and_then(|value| {
            let rest = condition.rest.trim();
            if rest.is_empty() {
                Ok(value)
            } else {
                Err(format!("did not expect \"{rest}\""))
            }
        });
        Some(result.unwrap_or_else(|error| {
            log::warn!("shaders.properties: program.{program}.enabled={text}: {error}");
            true
        }))
    }

    /// The profile the values amount to. If there are several, the one that sets the most options the pack has.
    pub fn current_profile(
        &self,
        defs: &BTreeMap<String, OptionDef>,
        values: &OptionValues,
    ) -> Option<&str> {
        let mut best: Option<(usize, &str)> = None;
        for (name, profile) in &self.profiles {
            let known = profile.options.iter();
            let known = known.filter_map(|(option, value)| Some((defs.get(option)?, value)));
            let mut count = 0;
            let mut matches = true;
            for (def, value) in known {
                count += 1;
                matches &= current(def, values) == value;
            }
            if matches && count > best.map_or(0, |(most, _)| most) {
                best = Some((count, name.as_str()));
            }
        }
        best.map(|(_, name)| name)
    }
}

/// `block.properties`: which id a block has in `mc_Entity`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockIds {
    ids: BTreeMap<String, i32>,
}

/// Blocks without a namespace are Minecraft's. Old numeric ids stay as they are.
fn block_name(name: &str) -> String {
    let (first, rest) = name.split_once(':').unwrap_or((name, ""));
    let numeric = first.chars().all(|c| c.is_ascii_digit());
    let namespaced = name.contains(':') && !rest.split(':').next().is_some_and(|s| s.contains('='));
    if numeric || namespaced {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    }
}

impl BlockIds {
    pub(crate) fn parse(lines: &[String]) -> Self {
        let mut ids = BTreeMap::new();
        for (key, value) in pairs(lines) {
            let id = key.strip_prefix("block.").and_then(|id| id.parse().ok());
            let Some(id) = id else { continue };
            for name in value.split_whitespace() {
                ids.entry(block_name(name)).or_insert(id);
            }
        }
        Self { ids }
    }

    /// The id for `minecraft:grass` or `grass`, or with states as the pack wrote them (`grass:snowy=true`).
    pub fn get(&self, block: &str) -> Option<i32> {
        self.ids.get(&block_name(block)).copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, i32)> {
        self.ids.iter().map(|(name, id)| (name.as_str(), *id))
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::PackFiles;
    use crate::options::scan_options;
    use crate::preprocess::property_lines;

    fn lines(text: &str) -> Result<Vec<String>, String> {
        let files = PackFiles::from_texts(&[("x.properties", text), ("a.glsl", "#define FANCY")]);
        let options = scan_options(&files);
        property_lines(&files, "x.properties", &options, &BTreeMap::new())
            .map_err(|fault| fault.message)
    }

    #[test]
    fn profiles_have_a_budget_for_the_whole_file() {
        // Review item 8: 300 profiles, each naming all before it and 500 options of its own.
        // 200, so that the limit on the number of profiles does not end it first.
        let text: Vec<String> = (0..200)
            .map(|n| {
                let earlier: String = (0..n).map(|m| format!("profile.P{m} ")).collect();
                let own: String = (0..500).map(|k| format!("O{n}_{k}=1 ")).collect();
                format!("profile.P{n}={earlier}{own}")
            })
            .collect();
        let started = std::time::Instant::now();
        let properties = Properties::parse(&text);
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        let too_large = properties.too_large.unwrap_or_default();
        assert!(too_large.contains("written out"), "{too_large}");
        assert!(properties.profiles.is_empty());
        let many: Vec<String> = (0..300).map(|n| format!("profile.P{n}=A")).collect();
        let too_large = Properties::parse(&many).too_large.unwrap_or_default();
        assert!(too_large.contains("list of profiles"), "{too_large}");
        // What real packs do stays as it was.
        let text = [
            "profile.LOW=!A program.x !program.composite1".to_owned(),
            "profile.HIGH=profile.LOW A !program.y".to_owned(),
        ];
        let properties = Properties::parse(&text);
        assert!(properties.too_large.is_none());
        assert_eq!(
            properties.profiles["HIGH"].disabled_programs,
            ["composite1", "y"]
        );
    }

    #[test]
    fn a_profile_disables_many_programs_in_linear_time() {
        // Review item 12: 100,000 different `!program.N` in one profile.
        let words: String = (0..100_000).map(|n| format!("!program.p{n} ")).collect();
        let text = vec![format!("profile.P={words}program.p5 !program.p5")];
        let started = std::time::Instant::now();
        let properties = Properties::parse(&text);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        let disabled = &properties.profiles["P"].disabled_programs;
        assert_eq!(disabled.len(), 100_000);
        assert_eq!(disabled.first().map(String::as_str), Some("p0"));
        // Enabled and disabled again, it goes to the end, as before.
        assert_eq!(disabled.last().map(String::as_str), Some("p5"));
    }

    #[test]
    fn shaders_properties() -> Result<(), String> {
        let properties = Properties::parse(&lines(
            "# if this were a directive, it would have no end\n\
             profile.LOW = SIZE=1 !FANCY !program.composite1\n\
             profile.HIGH=profile.LOW SIZE:4 \\\n  GLOW\n\
             profile.LOOP=profile.LOOP A\n\
             flip.composite1.colortex2=false\nflip.composite.gaux1=true\nflip.composite.nothing=true\n\
             #ifdef FANCY\nclouds=off\n#else\nclouds=fast\n#endif\n",
        )?);
        assert_eq!(properties.profile_order, ["LOW", "HIGH", "LOOP"]);
        let options = |name: &str| -> Vec<(&str, &str)> {
            let profile = properties.profiles.get(name).into_iter();
            profile
                .flat_map(|profile| &profile.options)
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect()
        };
        assert_eq!(options("LOW"), [("FANCY", "false"), ("SIZE", "1")]);
        let high = [("FANCY", "false"), ("GLOW", "true"), ("SIZE", "4")];
        assert_eq!(options("HIGH"), high);
        assert_eq!(options("LOOP"), [("A", "true")]);
        assert_eq!(properties.profiles["LOW"].disabled_programs, ["composite1"]);
        let flips = BTreeMap::from([
            (("composite1".to_owned(), 2), false),
            (("composite".to_owned(), 4), true),
        ]);
        assert_eq!(properties.flips, flips);
        assert_eq!(properties.entries["clouds"], "off");
        Ok(())
    }

    fn overrides<'a>(properties: &'a Properties, program: &str) -> Vec<(u32, &'a str)> {
        let program = Program::parse(program).into_iter();
        program
            .flat_map(|program| properties.textures_for(program))
            .collect()
    }

    #[test]
    fn custom_textures() -> Result<(), String> {
        let properties = Properties::parse(&lines(
            "texture.gbuffers.noisetex=textures/noise.png\ntexture.deferred.gaux2 = /textures/../LUT.PNG\n\
             #ifdef FANCY\ntexture.final.colortex3=fancy.png\n#else\ntexture.final.colortex3=plain.png\n#endif\n\
             #if MC_VERSION < 10000\ntexture.final.colortex4=old.png\n#endif\n",
        )?);
        let gaux2 = [(5, "LUT.PNG")];
        let noise = [(13, "textures/noise.png")];
        assert_eq!(overrides(&properties, "gbuffers_water"), noise);
        assert_eq!(overrides(&properties, "shadow"), noise);
        assert_eq!(overrides(&properties, "deferred"), gaux2);
        assert_eq!(overrides(&properties, "deferred7"), gaux2);
        assert_eq!(overrides(&properties, "final"), [(3, "fancy.png")]);
        assert!(overrides(&properties, "composite").is_empty());
        Ok(())
    }

    #[test]
    fn specific_textures_go_first() -> Result<(), String> {
        let properties = Properties::parse(&lines(
            "texture.gbuffers_water.noisetex=water.png\ntexture.composite1.noisetex=composite1.png\n\
             texture.final.noisetex=final.png\ntexture.shadowcomp2.noisetex=shadowcomp2.png\n\
             texture.shadowcomp.noisetex=shadowcomp.png\ntexture.shadow.noisetex=shadow.png\n\
             texture.gbuffers.noisetex=gbuffers.png\ntexture.composite.noisetex=composite.png\n\
             texture.deferred.noisetex=deferred.png\ntexture.noise=noise.png\n\
             texture.composite.gaux2=first.png\ntexture.composite.colortex5=second.png\n",
        )?);
        let noise = |program: &str| {
            let mut found = overrides(&properties, program).into_iter();
            found.find(|(binding, _)| *binding == 13)
        };
        for (program, path) in [
            ("gbuffers_water", "water.png"),
            ("gbuffers_terrain", "gbuffers.png"),
            ("shadow", "shadow.png"),
            ("shadowcomp", "shadowcomp.png"),
            ("shadowcomp2", "shadowcomp2.png"),
            ("prepare", "noise.png"),
            ("prepare3", "noise.png"),
            ("deferred", "deferred.png"),
            ("deferred15", "deferred.png"),
            ("composite", "composite.png"),
            ("composite1", "composite1.png"),
            ("composite2", "composite.png"),
            ("final", "final.png"),
        ] {
            assert_eq!(noise(program), Some((13, path)), "{program}");
        }
        // Two names of one sampler, so the last line counts.
        let composite = [(5, "second.png"), (13, "composite.png")];
        assert_eq!(overrides(&properties, "composite"), composite);

        // Without lines of their own, these have those of the stages that cover them too.
        let line = |stage: &str| format!("texture.{stage}.normals={stage}.png");
        let only = |stage: &str| Properties::parse(&[line(stage)]);
        assert_eq!(
            overrides(&only("shadow"), "shadowcomp4"),
            [(31, "shadow.png")]
        );
        assert_eq!(
            overrides(&only("gbuffers"), "shadow"),
            [(31, "gbuffers.png")]
        );
        assert_eq!(
            overrides(&only("prepare"), "prepare1"),
            [(31, "prepare.png")]
        );
        assert!(overrides(&only("shadowcomp"), "shadow").is_empty());
        assert!(overrides(&only("gbuffers"), "shadowcomp").is_empty());
        Ok(())
    }

    #[test]
    fn textures_nobody_can_read_are_left_out() {
        for line in [
            "texture.composite.colortex1=lut.bin TEXTURE_3D RGBA8 32 32 32 RGBA UNSIGNED_BYTE",
            "texture.composite.colortex1=lut.png TEXTURE_2D RGBA8 32 32 RGBA lut.png",
            "texture.composite.colortex1=minecraft:textures/atlas/blocks.png",
            "texture.composite.colortex1=lut.jpg",
            "texture.composite.colortex1=png",
            "texture.composite.colortex1=../lut.png",
            "texture.composite.colortex1=/textures/../../lut.png",
            "texture.composite.colortex1=",
            "texture.composite.colortex16=lut.png",
            "texture.composite.mystery=lut.png",
            "texture.composite16.colortex1=lut.png",
            "texture.gbuffers_mystery.colortex1=lut.png",
            "texture.composite=lut.png",
            "texture.noise=noise",
        ] {
            let properties = Properties::parse(&[line.to_owned()]);
            assert!(properties.textures.is_empty(), "{line}");
        }
    }

    #[test]
    fn custom_uniforms() -> Result<(), String> {
        let properties = Properties::parse(&lines(
            "uniform.vec2.pixel=vec2( \\\n    1.0 / viewWidth, \\\n    1.0 / viewHeight)\n\
             variable.float.day = a == b\nuniform.int.count=1\nuniform.bool.gone=true\n\
             uniform.mat4.no=1\nuniform.float.2x=1\nuniform.float.a.b=1\nuniform.float=1\nuniform.float.=1\n\
             uniform.float.last=2\nvariable.int.gone=3\nuniform.float.count=4\n",
        )?);
        let entry = |name: &str, ty, slot, expression: &str| CustomEntry {
            name: name.to_owned(),
            ty,
            slot,
            expression: expression.to_owned(),
        };
        use CustomUniformType::{Float, Int, Vec2};
        let pixel = "vec2( 1.0 / viewWidth, 1.0 / viewHeight)";
        let expected = [
            entry("pixel", Vec2, Some(0), pixel),
            entry("day", Float, None, "a == b"),
            entry("count", Float, Some(1), "4"),
            entry("gone", Int, None, "3"),
            entry("last", Float, Some(2), "2"),
        ];
        assert_eq!(properties.custom, expected);
        let slots = properties.custom_slots();
        let slots: Vec<_> = slots
            .iter()
            .map(|slot| (slot.name.as_str(), slot.ty, slot.slot))
            .collect();
        let expected = [("pixel", Vec2, 0), ("count", Float, 1), ("last", Float, 2)];
        assert_eq!(slots, expected);

        let mut globals: crate::layout::MakoPackGlobals = bytemuck::Zeroable::zeroed();
        globals.screen_size = [4.0, 2.0, 0.0, 0.0];
        let inputs = crate::expr::ExprInputs {
            globals: &globals,
            frame_time: 0.0,
            biome: 0,
            temperature: 0.0,
            rainfall: 0.0,
        };
        let uniforms = crate::expr::CustomUniforms::new(&properties.custom);
        let values = uniforms.evaluate(&mut crate::expr::ExprState::default(), &inputs);
        assert_eq!(values[0], [0.25, 0.5, 0.0, 0.0]);
        Ok(())
    }

    #[test]
    fn custom_uniforms_can_run_out_of_slots() {
        let lines: Vec<String> = (0..70)
            .flat_map(|n| {
                [
                    format!("variable.int.v{n}=1"),
                    format!("uniform.int.u{n}=1"),
                ]
            })
            .collect();
        let properties = Properties::parse(&lines);
        assert_eq!(properties.custom.len(), 140);
        let slots: Vec<usize> = properties
            .custom_slots()
            .iter()
            .map(|slot| slot.slot)
            .collect();
        assert_eq!(slots, (0..CUSTOM_UNIFORM_SLOTS).collect::<Vec<_>>());
    }

    #[test]
    fn color_targets() {
        let known = [
            ("gcolor", 0),
            ("gaux4", 7),
            ("colortex9", 9),
            ("colortex15", 15),
        ];
        for (name, index) in known {
            assert_eq!(color_target(name), Some(index), "{name}");
        }
        for name in [
            "colortex16",
            "colortex01",
            "colortex+1",
            "colortex",
            "depthtex0",
        ] {
            assert_eq!(color_target(name), None, "{name}");
        }
    }

    #[test]
    fn profiles_build_on_each_other() -> Result<(), String> {
        let mut text =
            "profile.LOW=!program.composite1 !program.composite2 !program.composite1 A:1\n\
             profile.HIGH=profile.LOW program.composite1 A:2\nprofile.BACK=A:2 profile.LOW\n"
                .to_owned();
        for n in 0..40 {
            text += &format!(
                "profile.P{n}=profile.P{0} profile.P{0} profile.P{n} P{n}\n",
                n + 1
            );
        }
        let properties = Properties::parse(&lines(&text)?);
        let profile = |name: &str| &properties.profiles[name];
        assert_eq!(
            profile("LOW").disabled_programs,
            ["composite1", "composite2"]
        );
        assert_eq!(profile("HIGH").disabled_programs, ["composite2"]);
        assert_eq!(profile("HIGH").options["A"], "2");
        assert_eq!(profile("BACK").options["A"], "1");
        assert_eq!(profile("P0").options["P39"], "true");
        Ok(())
    }

    #[test]
    fn pack_settings() -> Result<(), String> {
        let pack = Properties::parse(&lines(
            "screen=<profile> SIZE [SHADOWS] <empty> *\nscreen.columns=3\n\
             screen.SHADOWS=DISTANCE\nscreen.SHADOWS.columns=1\nscreen.OTHER=\nsliders=SIZE DISTANCE\n\
             program.world-1/composite.enabled=FANCY\n\
             blend.gbuffers_water=ONE ZERO\nblend.gbuffers_water.gaux1=off\n\
             blend.world-1/composite.colortex9=SRC_ALPHA ONE_MINUS_SRC_ALPHA ONE DST_ALPHA\n\
             blend.composite1=ONE\nblend.composite2.nothing=off\n\
             vignette=false\nunderwaterOverlay=true\nweather=false\noldLighting=true\noldHandLight=false\n\
             separateAo=true\nshadowTerrain=true\nshadowTranslucent=false\nshadowEntities=true\n\
             shadowBlockEntities=maybe\n",
        )?)
        .pack;
        let option = |name: &str| ScreenEntry::Option(name.to_owned());
        let main = Screen {
            entries: vec![
                ScreenEntry::Profile,
                option("SIZE"),
                ScreenEntry::Screen("SHADOWS".to_owned()),
                ScreenEntry::Empty,
                ScreenEntry::Rest,
            ],
            columns: Some(3),
        };
        assert_eq!(pack.main_screen, Some(main));
        assert_eq!(pack.screens.len(), 2);
        let shadows = Screen {
            entries: vec![option("DISTANCE")],
            columns: Some(1),
        };
        assert_eq!(pack.screens["SHADOWS"], shadows);
        assert_eq!(pack.screens["OTHER"], Screen::default());
        assert_eq!(pack.sliders, ["SIZE", "DISTANCE"]);
        assert_eq!(pack.program_enabled["world-1/composite"], "FANCY");
        assert_eq!(pack.blend.len(), 3);
        let factors = |src, dst, src_alpha, dst_alpha| {
            Some(BlendOverride::Factors {
                src,
                dst,
                src_alpha,
                dst_alpha,
            })
        };
        use BlendFactor::{DstAlpha, One, OneMinusSrcAlpha, SrcAlpha, Zero};
        assert_eq!(pack.blend("gbuffers_water", 4), Some(BlendOverride::Off));
        assert_eq!(
            pack.blend("gbuffers_water", 0),
            factors(One, Zero, One, Zero)
        );
        assert_eq!(
            pack.blend("world-1/composite", 9),
            factors(SrcAlpha, OneMinusSrcAlpha, One, DstAlpha)
        );
        assert_eq!(pack.blend("composite1", 0), None);
        let read = [
            pack.vignette,
            pack.underwater_overlay,
            pack.weather,
            pack.old_lighting,
            pack.old_hand_light,
            pack.separate_ao,
            pack.shadow_terrain,
            pack.shadow_translucent,
            pack.shadow_entities,
            pack.shadow_block_entities,
        ];
        let (on, off) = (Some(true), Some(false));
        assert_eq!(read, [off, on, off, on, off, on, on, off, on, None]);
        assert_eq!(Properties::parse(&[]).pack, PackProperties::default());
        Ok(())
    }

    #[test]
    fn round_entity_shadows() -> Result<(), Box<dyn std::error::Error>> {
        // The setting, then whether they are drawn with and without a shadow program.
        for (text, setting, with, without) in [
            ("entityShadow=true", Some(true), true, true),
            ("entityShadow = false", Some(false), false, false),
            ("", None, false, true),
            ("entityShadow=maybe", None, false, true),
            // Another setting.
            ("shadowEntities=true", None, false, true),
        ] {
            let pack = Properties::parse(&lines(text)?).pack;
            assert_eq!(pack.entity_shadow, setting, "{text}");
            assert_eq!(pack.effective_entity_shadow(true), with, "{text}");
            assert_eq!(pack.effective_entity_shadow(false), without, "{text}");
        }
        let pack = Properties::parse(&lines("entityShadow=true")?).pack;
        assert_eq!(pack.shadow_entities, None);
        Ok(())
    }

    fn defs() -> BTreeMap<String, OptionDef> {
        scan_options(&PackFiles::from_texts(&[(
            "a.glsl",
            "#define ON\n//#define OFF\n#define SIZE 0 // [0 1 2]",
        )]))
    }

    fn choose(pairs: &[(&str, &str)]) -> OptionValues {
        let pairs = pairs.iter();
        pairs
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn programs_can_be_off() {
        let chosen = choose(&[("OFF", "true"), ("SIZE", "2")]);
        let enabled = |text: &str, values: &OptionValues| {
            let line = format!("program.composite1.enabled={text}");
            Properties::parse(&[line]).program_enabled("composite1", &defs(), values)
        };
        // With the defaults, and with the options chosen above.
        for (text, default, changed) in [
            ("ON", true, true),
            ("OFF", false, true),
            ("SIZE", false, true),
            ("true", true, true),
            ("false", false, false),
            ("!ON", false, false),
            ("ON && OFF", false, true),
            ("OFF||ON", true, true),
            // `&&` binds more tightly.
            ("ON || ON && OFF", true, true),
            ("(ON || ON) && !(OFF || SIZE)", true, false),
            // Not understood, so on.
            ("GONE", true, true),
            ("!GONE", true, true),
            ("OFF &&", true, true),
            ("(false", true, true),
            ("false false", true, true),
            ("", true, true),
        ] {
            assert_eq!(enabled(text, &choose(&[])), Some(default), "{text}");
            assert_eq!(enabled(text, &chosen), Some(changed), "{text}");
        }
        let deep = format!("{}false", "(".repeat(100_000));
        assert_eq!(enabled(&deep, &chosen), Some(true));
        let none = Properties::default().program_enabled("composite1", &defs(), &chosen);
        assert_eq!(none, None);
    }

    #[test]
    fn values_have_a_profile() -> Result<(), String> {
        let properties = Properties::parse(&lines(
            "profile.LOW=!ON SIZE=0\nprofile.MEDIUM=ON\nprofile.NORMAL=ON SIZE=0 GONE=1\n\
             profile.SAME=ON SIZE=0\nprofile.EMPTY=GONE\n",
        )?);
        let profile = |pairs: &[(&str, &str)]| {
            let found = properties.current_profile(&defs(), &choose(pairs));
            found.map(str::to_owned)
        };
        assert_eq!(profile(&[]).as_deref(), Some("NORMAL"));
        assert_eq!(profile(&[("ON", "false")]).as_deref(), Some("LOW"));
        assert_eq!(profile(&[("SIZE", "2")]).as_deref(), Some("MEDIUM"));
        assert_eq!(profile(&[("ON", "false"), ("SIZE", "2")]), None);
        Ok(())
    }

    #[test]
    fn block_properties() -> Result<(), String> {
        let ids = BlockIds::parse(&lines(
            "block.10001 = minecraft:grass tallgrass\nblock.10002=8 9 grass:snowy=true\n\
             block.10003=minecraft:grass\nblock.x=stone\nlayer.cutout=glass",
        )?);
        assert_eq!(ids.get("grass"), Some(10001));
        assert_eq!(ids.get("minecraft:tallgrass"), Some(10001));
        assert_eq!(ids.get("minecraft:grass:snowy=true"), Some(10002));
        assert_eq!(ids.get("8"), Some(10002));
        assert_eq!(ids.get("stone"), None);
        assert_eq!(ids.iter().count(), 5);
        Ok(())
    }
}
