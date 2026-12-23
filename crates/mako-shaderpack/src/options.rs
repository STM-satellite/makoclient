//! The settings packs keep in `#define` and `const` lines, their names in `lang/`, and the chosen values, which
//! are saved next to the pack as `<pack>.txt`.

use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Read};
use std::path::{Path, PathBuf};

use crate::budget::MAX_OPTIONS;
use crate::files::{PackFiles, valid_pack_name};
use crate::layout::OptionValues;

const MAX_VALUES_BYTES: u64 = 1024 * 1024;
const FALLBACK_LANGUAGE: &str = "en_US";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKind {
    /// `#define NAME`, or `//#define NAME` when off. Its values are `true` and `false`.
    Toggle,
    /// `#define NAME value // [the values]`
    Value,
    /// `const type NAME = value; // [the values]`
    Const,
}

/// A setting the pack offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionDef {
    pub name: String,
    pub kind: OptionKind,
    pub default: String,
    /// The default is always one of them.
    pub values: Vec<String>,
}

pub(crate) fn word(text: &str) -> Option<(&str, &str)> {
    let end = text
        .find(|c: char| c != '_' && !c.is_ascii_alphanumeric())
        .unwrap_or(text.len());
    (end > 0).then(|| text.split_at(end))
}

fn value_list(comment: &str) -> Vec<String> {
    let list = comment
        .split_once('[')
        .and_then(|(_, rest)| rest.split_once(']'));
    list.map_or_else(Vec::new, |(list, _)| {
        list.split_whitespace().map(str::to_owned).collect()
    })
}

/// The option a line declares, with the type if it is a constant.
fn option_line(line: &str) -> Option<(OptionDef, Option<&str>)> {
    let line = line.trim();
    let (off, code) = match line.strip_prefix("//") {
        Some(code) => (true, code.trim_start()),
        None => (false, line),
    };
    let (code, comment) = code.split_once("//").unwrap_or((code, ""));
    let values = value_list(comment);
    let option = |name: &str, kind, default: &str, mut values: Vec<String>| {
        if !values.iter().any(|value| value == default) {
            values.insert(0, default.to_owned());
        }
        OptionDef {
            name: name.to_owned(),
            kind,
            default: default.to_owned(),
            values,
        }
    };
    if let Some(rest) = code.strip_prefix("#define") {
        if !rest.starts_with([' ', '\t']) {
            return None;
        }
        let (name, value) = word(rest.trim_start())?;
        let value_text = value.trim();
        if value_text.is_empty() {
            let default = if off { "false" } else { "true" };
            let values = vec!["true".to_owned(), "false".to_owned()];
            return Some((option(name, OptionKind::Toggle, default, values), None));
        }
        let listed = !off && !values.is_empty() && value.starts_with([' ', '\t']);
        return listed.then(|| (option(name, OptionKind::Value, value_text, values), None));
    }
    let rest = code.strip_prefix("const ").filter(|_| !off)?;
    let (ty, rest) = word(rest.trim_start())?;
    let (name, rest) = word(rest.trim_start())?;
    let value = rest.trim().strip_prefix('=')?.strip_suffix(';')?.trim();
    (!values.is_empty()).then(|| (option(name, OptionKind::Const, value, values), Some(ty)))
}

/// The options of all files, by name. It stops after [`MAX_OPTIONS`] and one more, so that a pack with too
/// many is known as such without keeping them all.
pub(crate) fn scan_options(files: &PackFiles) -> BTreeMap<String, OptionDef> {
    const NOT_CODE: [&str; 3] = [".properties", ".lang", ".txt"];
    let mut options = BTreeMap::new();
    for (path, text) in files.iter() {
        if NOT_CODE.iter().any(|end| path.ends_with(end)) {
            continue;
        }
        let mut guard = None;
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            if let Some((option, _)) = option_line(line)
                // `#ifndef X` and then `#define X` is an include guard.
                && guard != Some(option.name.as_str())
            {
                options.entry(option.name.clone()).or_insert(option);
                if options.len() > MAX_OPTIONS {
                    return options;
                }
            }
            guard = line.trim().strip_prefix("#ifndef").map(str::trim);
        }
    }
    options
}

fn safe_value(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-'))
}

fn safe_name(name: &str) -> bool {
    word(name).is_some_and(|(_, rest)| rest.is_empty())
}

/// The text with the chosen option values written into it. Lines stay where they are.
pub(crate) fn apply_options(text: &str, chosen: &OptionValues, limit: usize) -> Option<String> {
    if text.len() > limit {
        return None;
    }
    let mut result = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if let Some((option, ty)) = option_line(line)
            && let Some(value) = chosen.get(&option.name)
        {
            if value.len() > limit {
                return None;
            }
            if safe_value(value) {
                let name = &option.name;
                let choice = match option.kind {
                    OptionKind::Toggle if value == "true" => format!("#define {name}"),
                    OptionKind::Toggle => format!("//#define {name}"),
                    OptionKind::Value => format!("#define {name} {value}"),
                    OptionKind::Const => {
                        format!("const {} {name} = {value};", ty.unwrap_or("float"))
                    }
                };
                let newline = line.ends_with('\n');
                if choice.len() + usize::from(newline) > limit - result.len() {
                    return None;
                }
                result.push_str(&choice);
                if newline {
                    result.push('\n');
                }
                continue;
            }
        }
        result.push_str(line);
        if result.len() > limit {
            return None;
        }
    }
    Some(result)
}

/// The values that are not the pack's defaults, without those of options it does not have.
pub fn changed_options(defs: &BTreeMap<String, OptionDef>, values: &OptionValues) -> OptionValues {
    values
        .iter()
        .filter(|(name, value)| defs.get(*name).is_some_and(|def| def.default != **value))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// `KEY=VALUE` lines with `#` comments. Leaves out what could not go into a shader.
pub fn parse_option_values(text: &str) -> OptionValues {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.trim(), value.trim()))
        .filter(|(name, value)| safe_name(name) && safe_value(value))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

/// The text [`parse_option_values`] reads.
pub fn write_option_values(values: &OptionValues) -> String {
    values
        .iter()
        .filter(|(name, value)| safe_name(name) && safe_value(value))
        .map(|(name, value)| format!("{name}={value}\n"))
        .collect()
}

/// `<pack>.txt` in the packs folder. `None` if this is no name for a pack.
pub fn options_path(packs_dir: &Path, pack: &str) -> Option<PathBuf> {
    valid_pack_name(pack).then(|| packs_dir.join(format!("{pack}.txt")))
}

fn checked_path(packs_dir: &Path, pack: &str) -> std::io::Result<PathBuf> {
    options_path(packs_dir, pack)
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "not a valid shader pack name"))
}

/// The saved values of a pack; empty if there are none.
pub fn load_option_values(packs_dir: &Path, pack: &str) -> std::io::Result<OptionValues> {
    let file = match std::fs::File::open(checked_path(packs_dir, pack)?) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(OptionValues::new()),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(MAX_VALUES_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_VALUES_BYTES {
        let message = "the saved shader options are too large";
        return Err(Error::new(ErrorKind::InvalidData, message));
    }
    Ok(parse_option_values(&String::from_utf8_lossy(&bytes)))
}

pub fn save_option_values(
    packs_dir: &Path,
    pack: &str,
    values: &OptionValues,
) -> std::io::Result<()> {
    std::fs::write(checked_path(packs_dir, pack)?, write_option_values(values))
}

/// What a pack's `lang/` folder calls its options, values and screens.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Language {
    entries: BTreeMap<String, String>,
}

impl Language {
    /// `lang/<code>.lang`. What it leaves out is in English.
    pub(crate) fn load(files: &PackFiles, code: &str) -> Self {
        let mut this = Self::default();
        for code in [FALLBACK_LANGUAGE, code] {
            let wanted = format!("lang/{code}.lang");
            let found = files
                .iter()
                .find(|(path, _)| path.eq_ignore_ascii_case(&wanted));
            this.add(found.map_or("", |(_, text)| text));
        }
        this
    }

    fn add(&mut self, text: &str) {
        for line in text.trim_start_matches('\u{feff}').lines() {
            if line.trim_start().starts_with('#') {
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                self.entries
                    .insert(key.trim().to_owned(), value.trim_start().to_owned());
            }
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    pub fn option_name(&self, option: &str) -> Option<&str> {
        self.get(&format!("option.{option}"))
    }

    pub fn option_comment(&self, option: &str) -> Option<&str> {
        self.get(&format!("option.{option}.comment"))
    }

    pub fn value_name(&self, option: &str, value: &str) -> Option<&str> {
        self.get(&format!("value.{option}.{value}"))
    }

    /// The value as the player sees it, with the option's prefix and suffix.
    pub fn value_text(&self, option: &str, value: &str) -> String {
        let part = |kind: &str| self.get(&format!("{kind}.{option}")).unwrap_or("");
        let name = self.value_name(option, value).unwrap_or(value);
        format!("{}{name}{}", part("prefix"), part("suffix"))
    }

    pub fn screen_name(&self, screen: &str) -> Option<&str> {
        self.get(&format!("screen.{screen}"))
    }

    pub fn screen_comment(&self, screen: &str) -> Option<&str> {
        self.get(&format!("screen.{screen}.comment"))
    }

    pub fn profile_name(&self, profile: &str) -> Option<&str> {
        self.get(&format!("profile.{profile}"))
    }

    /// There is one comment for all profiles.
    pub fn profile_comment(&self) -> Option<&str> {
        self.get("profile.comment")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, &str)]) -> OptionValues {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn option_lines() {
        let find = |line: &str| {
            option_line(line).map(|(option, _)| {
                let OptionDef {
                    name,
                    kind,
                    default,
                    values,
                } = option;
                (kind, format!("{name} {default} {}", values.join(",")))
            })
        };
        let toggle = |text: &str| Some((OptionKind::Toggle, text.to_owned()));
        assert_eq!(find("#define A // on"), toggle("A true true,false"));
        assert_eq!(find("  // #define A"), toggle("A false true,false"));
        assert_eq!(
            find("#define A 2 // Size [1 2 4] of it"),
            Some((OptionKind::Value, "A 2 1,2,4".to_owned()))
        );
        // The default belongs to the values even if the pack forgot it.
        assert_eq!(
            find("const int shadowMapResolution = 3000; // [1024 2048]\r"),
            Some((
                OptionKind::Const,
                "shadowMapResolution 3000 3000,1024,2048".to_owned()
            ))
        );
        for none in [
            "#define A 2",
            "//#define A 2 // [1 2]",
            "#define A(x) x // [1 2]",
            "const int a = 2;",
            "// const int a = 2; // [1 2]",
            "#defined A",
            "float a = 2; // [1 2]",
        ] {
            assert_eq!(find(none), None, "{none}");
        }
    }

    #[test]
    fn only_code_has_options() {
        let files = PackFiles::from_texts(&[
            ("a.glsl", "#define CODE"),
            ("shaders.properties", "#define NOT_THIS"),
            ("notes.txt", "#define NOR_THIS"),
            ("lang/en_US.lang", "#define NOR_THAT"),
        ]);
        let options = scan_options(&files);
        assert_eq!(options.keys().collect::<Vec<_>>(), ["CODE"]);
    }

    #[test]
    fn choices_go_into_the_text() {
        let text = "#define A // [x]\r\n//#define B\nconst float C = 1.0; // [1.0 2.0]\n\
            #define D 1 // [1 2]\nA B C D";
        assert!(apply_options(text, &values(&[("D", &"1".repeat(256))]), text.len()).is_none());
        let chosen = values(&[("A", "false"), ("B", "true"), ("C", "2.0"), ("D", "2")]);
        assert_eq!(
            apply_options(text, &chosen, text.len())
                .as_deref()
                .unwrap_or_default(),
            "//#define A\n#define B\nconst float C = 2.0;\n#define D 2\nA B C D"
        );
        assert_eq!(
            apply_options(text, &values(&[("D", "2; evil")]), text.len())
                .as_deref()
                .unwrap_or_default(),
            text
        );
        assert_eq!(
            apply_options(text, &OptionValues::new(), text.len())
                .as_deref()
                .unwrap_or_default(),
            text
        );
    }

    #[test]
    fn only_changes_are_kept() {
        let files = PackFiles::from_texts(&[("a.glsl", "#define A\n#define D 1 // [1 2]")]);
        let chosen = values(&[("A", "true"), ("D", "2"), ("GONE", "1")]);
        let changed = changed_options(&scan_options(&files), &chosen);
        assert_eq!(changed, values(&[("D", "2")]));
    }

    #[test]
    fn values_survive_the_file() -> std::io::Result<()> {
        let chosen = values(&[("SIZE", "-1.5"), ("A", "false")]);
        assert_eq!(write_option_values(&chosen), "A=false\nSIZE=-1.5\n");
        assert_eq!(parse_option_values(&write_option_values(&chosen)), chosen);
        let read = parse_option_values("\u{feff}#Mon\r\n A = 1 \r\nB=x;y\nC=\nno line\nD E=1\n=2");
        assert_eq!(read, values(&[("A", "1")]));
        let unsafe_values = values(&[("A", "1\nB=2"), ("C D", "1")]);
        assert_eq!(write_option_values(&unsafe_values), "");

        let dir = std::env::temp_dir().join(format!("mako-pack-options-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let missing = load_option_values(&dir, "Pack.zip");
        let saved = save_option_values(&dir, "Pack.zip", &chosen);
        let loaded = load_option_values(&dir, "Pack.zip");
        let there = dir.join("Pack.zip.txt").is_file();
        std::fs::remove_dir_all(&dir)?;
        saved?;
        assert!(there);
        assert_eq!(missing?, OptionValues::new());
        assert_eq!(loaded?, chosen);
        assert_eq!(options_path(&dir, "../evil"), None);
        assert!(save_option_values(&dir, "../evil", &chosen).is_err());
        assert!(load_option_values(&dir, "../evil").is_err());
        Ok(())
    }

    #[test]
    fn languages_fall_back_to_english() {
        let files = PackFiles::from_texts(&[
            (
                "lang/en_us.lang",
                "\u{feff}# text\noption.A=Size\noption.A.comment=How big = how slow\nprefix.A=~\nsuffix.A= px\n\
                 value.A.2=two\nscreen.S=Shadows\nscreen.S.comment=Dark\nprofile.LOW=Low\nprofile.comment=All",
            ),
            ("lang/cs_CZ.lang", "option.A=Velikost\r\n"),
        ]);
        let czech = Language::load(&files, "cs_cz");
        assert_eq!(czech.option_name("A"), Some("Velikost"));
        assert_eq!(czech.option_comment("A"), Some("How big = how slow"));
        assert_eq!(czech.value_name("A", "2"), Some("two"));
        assert_eq!(czech.value_text("A", "2"), "~twopx");
        assert_eq!(czech.value_text("B", "3"), "3");
        assert_eq!(czech.screen_name("S"), Some("Shadows"));
        assert_eq!(czech.screen_comment("S"), Some("Dark"));
        assert_eq!(czech.profile_name("LOW"), Some("Low"));
        assert_eq!(czech.profile_comment(), Some("All"));
        let unknown = Language::load(&files, "xx_XX");
        assert_eq!(unknown.option_name("A"), Some("Size"));
        let none = Language::load(&PackFiles::default(), "en_US");
        assert_eq!(none, Language::default());
    }
}
