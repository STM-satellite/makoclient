//! `shaders.properties` and `block.properties`.

use std::collections::BTreeMap;

use crate::layout::COLORTEX_COUNT;

const MAX_PROFILE_DEPTH: usize = 16;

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
            digits.parse().ok().filter(|_| digits.len() == 1)?
        }
    };
    (u32::from(index) < COLORTEX_COUNT).then_some(index)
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
    /// `flip.<program>.<buffer>`, by program and `colortex` number.
    pub flips: BTreeMap<(String, u8), bool>,
}

fn pairs(lines: &[String]) -> impl Iterator<Item = (&str, &str)> {
    lines
        .iter()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
}

fn add_profile(entries: &BTreeMap<String, String>, name: &str, into: &mut Profile, depth: usize) {
    let Some(text) = entries.get(&format!("profile.{name}")) else {
        return;
    };
    for word in text.split_whitespace() {
        if let Some(other) = word.strip_prefix("profile.") {
            if depth < MAX_PROFILE_DEPTH {
                add_profile(entries, other, into, depth + 1);
            }
        } else if let Some(program) = word.strip_prefix("!program.") {
            into.disabled_programs.push(program.to_owned());
        } else {
            let (name, value) = match word.split_once(['=', ':']) {
                Some(pair) => pair,
                None => match word.strip_prefix('!') {
                    Some(name) => (name, "false"),
                    None => (word, "true"),
                },
            };
            into.options.insert(name.to_owned(), value.to_owned());
        }
    }
}

impl Properties {
    pub(crate) fn parse(lines: &[String]) -> Self {
        let mut this = Self::default();
        for (key, value) in pairs(lines) {
            this.entries.insert(key.to_owned(), value.to_owned());
            let flip = key
                .strip_prefix("flip.")
                .and_then(|rest| rest.split_once('.'))
                .and_then(|(program, buffer)| Some((program, color_target(buffer)?)))
                .zip(value.parse().ok());
            if let Some(((program, buffer), flip)) = flip {
                this.flips.insert((program.to_owned(), buffer), flip);
            }
        }
        for key in this.entries.keys() {
            if let Some(name) = key.strip_prefix("profile.") {
                let mut profile = Profile::default();
                add_profile(&this.entries, name, &mut profile, 0);
                this.profiles.insert(name.to_owned(), profile);
            }
        }
        this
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
    use crate::preprocess::{property_lines, scan_options};

    fn lines(text: &str) -> Result<Vec<String>, String> {
        let files = PackFiles::from_texts(&[("x.properties", text), ("a.glsl", "#define FANCY")]);
        let options = scan_options(&files);
        property_lines(&files, "x.properties", &options, &BTreeMap::new())
            .map_err(|fault| fault.message)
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
