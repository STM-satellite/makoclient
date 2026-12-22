//! Includes, macros and conditions, and the settings packs keep in `#define` lines.
//!
//! The result is a token stream in which every token knows its original file and line, so later steps can move
//! code around without losing track of where an error belongs.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use crate::error::{Fault, SourceErrorKind};
use crate::files::{PackFiles, resolve};
use crate::lex::{Hide, Kind, Token, lex};

/// Enough for the largest packs; stops includes and macros that double forever.
const MAX_TOKENS: usize = 2_000_000;
const MAX_INCLUDE_DEPTH: usize = 64;
const MAX_NESTING: usize = 64;
const MACROS: [(&str, &str); 3] = [
    ("MC_VERSION", "10809"),
    ("MC_GL_VERSION", "330"),
    ("MC_GLSL_VERSION", "330"),
];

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
    pub values: Vec<String>,
}

fn word(text: &str) -> Option<(&str, &str)> {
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
    if let Some(rest) = code.strip_prefix("#define") {
        if !rest.starts_with([' ', '\t']) {
            return None;
        }
        let (name, value) = word(rest.trim_start())?;
        let named = |kind, default: &str, values| OptionDef {
            name: name.to_owned(),
            kind,
            default: default.to_owned(),
            values,
        };
        let value_text = value.trim();
        if value_text.is_empty() {
            let default = if off { "false" } else { "true" };
            let values = vec!["true".to_owned(), "false".to_owned()];
            return Some((named(OptionKind::Toggle, default, values), None));
        }
        let listed = !off && !values.is_empty() && value.starts_with([' ', '\t']);
        return listed.then(|| (named(OptionKind::Value, value_text, values), None));
    }
    let rest = code.strip_prefix("const ").filter(|_| !off)?;
    let (ty, rest) = word(rest.trim_start())?;
    let (name, rest) = word(rest.trim_start())?;
    let value = rest.trim().strip_prefix('=')?.strip_suffix(';')?.trim();
    (!values.is_empty()).then(|| {
        let option = OptionDef {
            name: name.to_owned(),
            kind: OptionKind::Const,
            default: value.to_owned(),
            values,
        };
        (option, Some(ty))
    })
}

/// The options of all files, by name.
pub(crate) fn scan_options(files: &PackFiles) -> BTreeMap<String, OptionDef> {
    let mut options = BTreeMap::new();
    for (path, text) in files.iter() {
        if path.ends_with(".properties") || path.ends_with(".lang") {
            continue;
        }
        let mut guard = None;
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            if let Some((option, _)) = option_line(line)
                // `#ifndef X` and then `#define X` is an include guard.
                && guard != Some(option.name.as_str())
            {
                options.entry(option.name.clone()).or_insert(option);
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

/// The text with the chosen option values written into it. Lines stay where they are.
fn apply_options(text: &str, chosen: &BTreeMap<String, String>) -> String {
    let mut result = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let choice = option_line(line).and_then(|(option, ty)| {
            let value = chosen.get(&option.name).filter(|value| safe_value(value))?;
            let name = &option.name;
            Some(match option.kind {
                OptionKind::Toggle if value == "true" => format!("#define {name}"),
                OptionKind::Toggle => format!("//#define {name}"),
                OptionKind::Value => format!("#define {name} {value}"),
                OptionKind::Const => format!("const {} {name} = {value};", ty.unwrap_or("float")),
            })
        });
        match choice {
            Some(choice) => {
                result.push_str(&choice);
                if line.ends_with('\n') {
                    result.push('\n');
                }
            }
            None => result.push_str(line),
        }
    }
    result
}

#[derive(Debug)]
struct Macro {
    params: Option<Vec<Rc<str>>>,
    body: Vec<Token>,
}

struct Condition {
    outer: bool,
    active: bool,
    taken: bool,
    seen_else: bool,
}

/// A program file after preprocessing.
pub(crate) struct Preprocessed {
    pub tokens: Vec<Token>,
    /// Comments in code that is not conditioned away: packs put directives in them.
    pub comments: Vec<Token>,
    /// What [`Token::file`] means.
    pub files: Vec<String>,
}

struct Preprocessor<'a> {
    files: &'a PackFiles,
    chosen: &'a BTreeMap<String, String>,
    names: Vec<String>,
    stack: Vec<String>,
    macros: HashMap<Rc<str>, Rc<Macro>>,
    conditions: Vec<Condition>,
    pending: Vec<Token>,
    out: Vec<Token>,
    comments: Vec<Token>,
    version: String,
    spent: usize,
}

type Outcome<T> = Result<T, Fault>;

impl<'a> Preprocessor<'a> {
    fn new(files: &'a PackFiles, chosen: &'a BTreeMap<String, String>) -> Self {
        let mut this = Self {
            files,
            chosen,
            names: Vec::new(),
            stack: Vec::new(),
            macros: HashMap::new(),
            conditions: Vec::new(),
            pending: Vec::new(),
            out: Vec::new(),
            comments: Vec::new(),
            version: "110".to_owned(),
            spent: 0,
        };
        for (name, value) in MACROS {
            this.define(name, value);
        }
        this
    }

    fn define(&mut self, name: &str, value: &str) {
        let body = lex(value, 0, 0);
        self.macros
            .insert(name.into(), Rc::new(Macro { params: None, body }));
    }

    fn fault(&self, kind: SourceErrorKind, at: &Token, message: impl Into<String>) -> Fault {
        let file = self.names.get(at.file as usize);
        Fault {
            kind,
            file: file.cloned().unwrap_or_default(),
            line: Some(at.line),
            message: message.into(),
        }
    }

    fn bad<T>(&self, at: &Token, message: impl Into<String>) -> Outcome<T> {
        Err(self.fault(SourceErrorKind::Preprocess, at, message))
    }

    fn spend(&mut self, tokens: usize, at: &Token) -> Outcome<()> {
        self.spent += tokens;
        if self.spent > MAX_TOKENS {
            return self.bad(at, "the shader is too large after includes and macros");
        }
        Ok(())
    }

    fn active(&self) -> bool {
        self.conditions.last().is_none_or(|last| last.active)
    }

    fn file(&mut self, path: &str) -> Outcome<()> {
        let index = match self.names.iter().position(|name| name == path) {
            Some(index) => index,
            None => {
                self.names.push(path.to_owned());
                self.names.len() - 1
            }
        };
        let text = apply_options(self.files.get(path).unwrap_or(""), self.chosen);
        self.stack.push(path.to_owned());
        self.source(lex(&text, index as u32, 1))?;
        self.stack.pop();
        Ok(())
    }

    fn source(&mut self, tokens: Vec<Token>) -> Outcome<()> {
        if let Some(first) = tokens.first() {
            self.spend(tokens.len(), first)?;
        }
        let mut tokens = tokens.into_iter().peekable();
        while let Some(token) = tokens.next() {
            if token.first && token.is("#") {
                let mut line = Vec::new();
                while let Some(next) = tokens.next_if(|next| !next.first) {
                    if next.kind != Kind::Comment {
                        line.push(next);
                    } else if self.active() {
                        self.comments.push(next);
                    }
                }
                self.directive(&token, &line)?;
            } else if self.active() {
                if token.kind == Kind::Comment {
                    self.comments.push(token);
                } else {
                    self.pending.push(token);
                }
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> Outcome<()> {
        let pending = std::mem::take(&mut self.pending);
        let expanded = self.expand(pending, 0)?;
        self.out.extend(expanded);
        Ok(())
    }

    fn directive(&mut self, hash: &Token, line: &[Token]) -> Outcome<()> {
        let Some((name, rest)) = line.split_first() else {
            return Ok(());
        };
        match &*name.text {
            "if" | "ifdef" | "ifndef" => {
                let outer = self.active();
                let holds = outer && self.condition(name, rest)?;
                self.conditions.push(Condition {
                    outer,
                    active: holds,
                    taken: holds,
                    seen_else: false,
                });
            }
            "elif" => {
                let Some(last) = self.conditions.last() else {
                    return self.bad(hash, "#elif without #if");
                };
                if last.seen_else {
                    return self.bad(hash, "#elif after #else");
                }
                let holds = last.outer && !last.taken && self.condition(name, rest)?;
                if let Some(last) = self.conditions.last_mut() {
                    last.active = holds;
                    last.taken |= holds;
                }
            }
            "else" => match self.conditions.last_mut() {
                Some(last) if !last.seen_else => {
                    last.active = last.outer && !last.taken;
                    last.seen_else = true;
                }
                _ => return self.bad(hash, "#else without #if"),
            },
            "endif" => {
                if self.conditions.pop().is_none() {
                    return self.bad(hash, "#endif without #if");
                }
            }
            _ if !self.active() => {}
            "define" => {
                self.flush()?;
                self.define_line(hash, rest)?;
            }
            "undef" => {
                self.flush()?;
                if let Some(name) = rest.first() {
                    self.macros.remove(&name.text);
                }
            }
            "include" => {
                self.flush()?;
                self.include(hash, rest)?;
            }
            "version" => {
                if let Some(version) = rest.first() {
                    self.version = version.text.to_string();
                }
            }
            "error" => {
                let words: Vec<&str> = rest.iter().map(|token| &*token.text).collect();
                return self.bad(hash, format!("#error {}", words.join(" ")));
            }
            "extension" | "pragma" | "line" => {}
            other => return self.bad(hash, format!("unknown directive #{other}")),
        }
        Ok(())
    }

    fn define_line(&mut self, hash: &Token, rest: &[Token]) -> Outcome<()> {
        let Some((name, rest)) = rest.split_first().filter(|(name, _)| name.is_ident()) else {
            return self.bad(hash, "#define needs a name");
        };
        let call = rest.first().is_some_and(|open| open.is("(") && !open.space);
        let (params, body) = if call {
            let Some(end) = rest.iter().position(|token| token.is(")")) else {
                return self.bad(hash, "the macro's parameters have no end");
            };
            let params = rest.get(1..end).unwrap_or_default();
            let named = params.iter().filter(|token| token.is_ident());
            let params = named.map(|token| token.text.clone()).collect();
            (Some(params), rest.get(end + 1..).unwrap_or_default())
        } else {
            (None, rest)
        };
        let body = body.to_vec();
        self.macros
            .insert(name.text.clone(), Rc::new(Macro { params, body }));
        Ok(())
    }

    fn include(&mut self, hash: &Token, rest: &[Token]) -> Outcome<()> {
        let quoted = rest.first().filter(|token| token.kind == Kind::Str);
        let Some(path) = quoted.map(|token| token.text.trim_matches('"')) else {
            return self.bad(hash, "#include needs a \"path\"");
        };
        let current = self.stack.last().map_or("", String::as_str);
        let folder = current.rsplit_once('/').map_or("", |(folder, _)| folder);
        let kind = SourceErrorKind::Include;
        let Some(target) = resolve(folder, path) else {
            return Err(self.fault(kind, hash, format!("\"{path}\" leaves the shader pack")));
        };
        if self.stack.contains(&target) {
            let chain = format!("{} -> {target}", self.stack.join(" -> "));
            let message = format!("files include each other: {chain}");
            return Err(self.fault(SourceErrorKind::IncludeCycle, hash, message));
        }
        if self.stack.len() >= MAX_INCLUDE_DEPTH {
            return Err(self.fault(kind, hash, "includes are nested too deeply"));
        }
        if self.files.get(&target).is_none() {
            return Err(self.fault(kind, hash, format!("cannot find \"{path}\"")));
        }
        self.file(&target)
    }

    fn condition(&mut self, name: &Token, rest: &[Token]) -> Outcome<bool> {
        if !name.is("if") && !name.is("elif") {
            let Some(what) = rest.first().filter(|token| token.is_ident()) else {
                return self.bad(name, format!("#{} needs a name", name.text));
            };
            return Ok(self.macros.contains_key(&what.text) == name.is("ifdef"));
        }
        let mut tokens = Vec::with_capacity(rest.len());
        let mut rest = rest.iter();
        while let Some(token) = rest.next() {
            if !token.is("defined") {
                tokens.push(token.clone());
                continue;
            }
            let mut what = rest.next();
            if what.is_some_and(|open| open.is("(")) {
                what = rest.next();
                rest.next();
            }
            let Some(what) = what else {
                return self.bad(name, "defined needs a name");
            };
            let known = self.macros.contains_key(&what.text);
            let value = if known { "1" } else { "0" };
            tokens.push(Token::new(Kind::Number, value, token));
        }
        let tokens = self.expand(tokens, 0)?;
        let mut expression = Expression {
            tokens: &tokens,
            at: 0,
            depth: 0,
        };
        let value = expression.binary(0);
        match value.filter(|_| expression.at == tokens.len()) {
            Some(value) => Ok(value != 0),
            None => self.bad(name, format!("cannot understand this #{}", name.text)),
        }
    }

    fn expand(&mut self, tokens: Vec<Token>, depth: usize) -> Outcome<Vec<Token>> {
        let mut out = Vec::with_capacity(tokens.len());
        let mut stack = tokens;
        stack.reverse();
        while let Some(token) = stack.pop() {
            if token.is("__LINE__") {
                let line = token.line.to_string();
                out.push(Token::new(Kind::Number, &line, &token));
                continue;
            }
            if token.is("__VERSION__") {
                out.push(Token::new(Kind::Number, &self.version, &token));
                continue;
            }
            let found = self.macros.get(&token.text).filter(|_| token.is_ident());
            let Some(found) = found.filter(|_| !token.hidden(&token.text)).cloned() else {
                out.push(token);
                continue;
            };
            let mut args = Vec::new();
            if let Some(params) = &found.params {
                if !stack.last().is_some_and(|next| next.is("(")) {
                    out.push(token);
                    continue;
                }
                args = self.arguments(&token, &mut stack)?;
                if params.is_empty() && args.iter().all(Vec::is_empty) {
                    args.clear();
                }
                if args.len() != params.len() {
                    let (want, got) = (params.len(), args.len());
                    let message = format!("{} takes {want} arguments, not {got}", token.text);
                    return self.bad(&token, message);
                }
            }
            if depth > MAX_NESTING {
                return self.bad(&token, "macros are nested too deeply");
            }
            let filled = self.fill(&token, &found, &args, depth)?;
            self.spend(filled.len() + 1, &token)?;
            stack.extend(filled.into_iter().rev());
        }
        Ok(out)
    }

    /// Takes `( ... )` off the stack.
    fn arguments(&self, name: &Token, stack: &mut Vec<Token>) -> Outcome<Vec<Vec<Token>>> {
        stack.pop();
        let mut args = vec![Vec::new()];
        let mut depth = 0_usize;
        while let Some(token) = stack.pop() {
            if token.is(")") && depth == 0 {
                return Ok(args);
            }
            if token.is(",") && depth == 0 {
                args.push(Vec::new());
                continue;
            }
            if token.is("(") {
                depth += 1;
            } else if token.is(")") {
                depth -= 1;
            }
            if let Some(last) = args.last_mut() {
                last.push(token);
            }
        }
        self.bad(name, format!("the call of {} has no end", name.text))
    }

    /// The macro's body with the arguments in it.
    fn fill(
        &mut self,
        call: &Token,
        found: &Macro,
        args: &[Vec<Token>],
        depth: usize,
    ) -> Outcome<Vec<Token>> {
        let hide = |outer: &Option<Rc<Hide>>| {
            Some(Rc::new(Hide {
                name: call.text.clone(),
                outer: outer.clone(),
            }))
        };
        let params = found.params.as_deref().unwrap_or_default();
        let mut expanded: Vec<Option<Vec<Token>>> = vec![None; args.len()];
        let mut out: Vec<Token> = Vec::with_capacity(found.body.len());
        let mut paste = false;
        for (at, token) in found.body.iter().enumerate() {
            if token.is("##") {
                paste = true;
                continue;
            }
            let pastes = paste || found.body.get(at + 1).is_some_and(|next| next.is("##"));
            let param = params.iter().position(|param| *param == token.text);
            let mut piece = match param.and_then(|param| Some((param, args.get(param)?))) {
                Some((_, arg)) if pastes => arg.clone(),
                Some((param, arg)) => {
                    let known = expanded.get(param).cloned().flatten();
                    let tokens = match known {
                        Some(tokens) => tokens,
                        None => self.expand(arg.clone(), depth + 1)?,
                    };
                    self.spend(tokens.len(), call)?;
                    if let Some(slot) = expanded.get_mut(param) {
                        *slot = Some(tokens.clone());
                    }
                    tokens
                }
                None => {
                    let mut token = token.clone();
                    (token.file, token.line) = (call.file, call.line);
                    token.hide = call.hide.clone();
                    vec![token]
                }
            };
            for token in &mut piece {
                token.hide = hide(&token.hide);
                token.first = false;
            }
            if std::mem::take(&mut paste)
                && let Some(last) = out.last_mut()
                && !piece.is_empty()
            {
                let next = piece.remove(0);
                last.text = format!("{}{}", last.text, next.text).into();
            }
            out.extend(piece);
        }
        Ok(out)
    }
}

/// Integer expressions of `#if`. Names that are not macros count as 0.
struct Expression<'a> {
    tokens: &'a [Token],
    at: usize,
    depth: usize,
}

const OPERATORS: [&[&str]; 10] = [
    &["||"],
    &["&&"],
    &["|"],
    &["^"],
    &["&"],
    &["==", "!="],
    &["<", ">", "<=", ">="],
    &["<<", ">>"],
    &["+", "-"],
    &["*", "/", "%"],
];

impl Expression<'_> {
    fn binary(&mut self, level: usize) -> Option<i64> {
        let Some(operators) = OPERATORS.get(level) else {
            return self.unary();
        };
        let mut left = self.binary(level + 1)?;
        while let Some(token) = self.tokens.get(self.at) {
            let Some(operator) = operators.iter().find(|operator| token.is(operator)) else {
                break;
            };
            self.at += 1;
            let right = self.binary(level + 1)?;
            let shift = right.clamp(0, 63) as u32;
            left = match *operator {
                "||" => i64::from(left != 0 || right != 0),
                "&&" => i64::from(left != 0 && right != 0),
                "|" => left | right,
                "^" => left ^ right,
                "&" => left & right,
                "==" => i64::from(left == right),
                "!=" => i64::from(left != right),
                "<" => i64::from(left < right),
                ">" => i64::from(left > right),
                "<=" => i64::from(left <= right),
                ">=" => i64::from(left >= right),
                "<<" => left.wrapping_shl(shift),
                ">>" => left.wrapping_shr(shift),
                "+" => left.wrapping_add(right),
                "-" => left.wrapping_sub(right),
                "*" => left.wrapping_mul(right),
                // May be behind a check that came out false, so it is no error.
                "/" => left.checked_div(right).unwrap_or(0),
                _ => left.checked_rem(right).unwrap_or(0),
            };
        }
        Some(left)
    }

    fn unary(&mut self) -> Option<i64> {
        if self.depth > MAX_NESTING {
            return None;
        }
        let token = self.tokens.get(self.at)?;
        self.at += 1;
        self.depth += 1;
        let value = match (token.kind, &*token.text) {
            (Kind::Number, text) => integer(text),
            (Kind::Ident, "true") => Some(1),
            (Kind::Ident, _) => Some(0),
            (_, "(") => {
                let value = self.binary(0)?;
                let closed = self.tokens.get(self.at).is_some_and(|token| token.is(")"));
                self.at += 1;
                closed.then_some(value)
            }
            (_, "!") => self.unary().map(|value| i64::from(value == 0)),
            (_, "-") => self.unary().map(i64::wrapping_neg),
            (_, "+") => self.unary(),
            (_, "~") => self.unary().map(|value| !value),
            _ => None,
        };
        self.depth -= 1;
        value
    }
}

pub(crate) fn integer(text: &str) -> Option<i64> {
    let text = text.trim_end_matches(['u', 'U', 'l', 'L']);
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        return i64::from_str_radix(hex, 16).ok();
    }
    match text.strip_prefix('0') {
        Some(octal) if !octal.is_empty() => i64::from_str_radix(octal, 8).ok(),
        _ => text.parse().ok(),
    }
}

pub(crate) fn preprocess(
    files: &PackFiles,
    path: &str,
    chosen: &BTreeMap<String, String>,
) -> Result<Preprocessed, Fault> {
    let mut this = Preprocessor::new(files, chosen);
    this.file(path)?;
    this.flush()?;
    if !this.conditions.is_empty() {
        return Err(Fault {
            kind: SourceErrorKind::Preprocess,
            file: path.to_owned(),
            line: None,
            message: "an #if has no #endif".to_owned(),
        });
    }
    Ok(Preprocessed {
        tokens: this.out,
        comments: this.comments,
        files: this.names,
    })
}

/// The lines of a `.properties` file that its conditions leave, with continued lines joined.
pub(crate) fn property_lines(
    files: &PackFiles,
    path: &str,
    options: &BTreeMap<String, OptionDef>,
    chosen: &BTreeMap<String, String>,
) -> Result<Vec<String>, Fault> {
    const DIRECTIVES: [&str; 8] = [
        "if", "ifdef", "ifndef", "elif", "else", "endif", "define", "undef",
    ];
    let mut this = Preprocessor::new(files, chosen);
    this.names.push(path.to_owned());
    for option in options.values() {
        let value = chosen.get(&option.name).unwrap_or(&option.default);
        match option.kind {
            OptionKind::Toggle if value == "true" => this.define(&option.name, ""),
            OptionKind::Value => this.define(&option.name, value),
            _ => {}
        }
    }
    let mut lines: Vec<String> = Vec::new();
    let mut continued = false;
    for (number, line) in (1..).zip(files.get(path).unwrap_or("").lines()) {
        let line = line.trim();
        // `# text` is a comment, only `#if` and the like are not.
        let directive = line.strip_prefix('#').and_then(word);
        if directive.is_some_and(|(name, _)| DIRECTIVES.contains(&name)) && !continued {
            this.source(lex(line, 0, number))?;
            continue;
        }
        if !this.active() || (!continued && (line.is_empty() || line.starts_with(['#', '!']))) {
            continue;
        }
        let (text, more) = match line.strip_suffix('\\') {
            Some(text) => (text, true),
            None => (line, false),
        };
        match lines.last_mut().filter(|_| continued) {
            Some(last) => last.push_str(text),
            None => lines.push(text.to_owned()),
        }
        continued = more;
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lex::render;

    fn run(
        files: &[(&str, &str)],
        chosen: &[(&str, &str)],
    ) -> Result<(String, Preprocessed), Fault> {
        let chosen = chosen
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        let files = PackFiles::from_texts(files);
        let result = preprocess(&files, "final.fsh", &chosen)?;
        let text = render(&result.tokens).0;
        let words: Vec<&str> = text.split_whitespace().collect();
        Ok((words.join(" "), result))
    }

    fn text(source: &str) -> Result<String, String> {
        run(&[("final.fsh", source)], &[])
            .map(|(text, _)| text)
            .map_err(|fault| fault.message)
    }

    #[test]
    fn includes_are_relative_or_from_the_root_and_keep_their_lines() -> Result<(), String> {
        let (text, result) = run(
            &[
                ("final.fsh", "a\n#include \"lib/one.glsl\"\nb"),
                (
                    "lib/one.glsl",
                    "c\n#include \"two.glsl\"\n#include \"/three.glsl\"\nd",
                ),
                ("lib/two.glsl", "\n\ne"),
                ("three.glsl", "f"),
            ],
            &[],
        )
        .map_err(|fault| fault.message)?;
        assert_eq!(text, "a c e f d b");
        let places: Vec<_> = result
            .tokens
            .iter()
            .map(|token| (result.files[token.file as usize].as_str(), token.line))
            .collect();
        let expected = [
            ("final.fsh", 1),
            ("lib/one.glsl", 1),
            ("lib/two.glsl", 3),
            ("three.glsl", 1),
            ("lib/one.glsl", 4),
            ("final.fsh", 3),
        ];
        assert_eq!(places, expected);
        Ok(())
    }

    #[test]
    fn bad_includes_say_where_they_are() {
        let fault = |files: &[(&str, &str)]| {
            run(files, &[])
                .err()
                .map(|fault| (fault.kind, fault.file, fault.line))
        };
        let cycle = fault(&[
            ("final.fsh", "#include \"a.glsl\""),
            ("a.glsl", "\n#include \"b.glsl\""),
            ("b.glsl", "\n\n#include \"a.glsl\""),
        ]);
        let at = |kind, file: &str, line| Some((kind, file.to_owned(), Some(line)));
        assert_eq!(cycle, at(SourceErrorKind::IncludeCycle, "b.glsl", 3));
        for path in ["missing.glsl", "../final.fsh", "/../x"] {
            let source = format!("\n#include \"{path}\"");
            let expected = at(SourceErrorKind::Include, "final.fsh", 2);
            assert_eq!(fault(&[("final.fsh", &source)]), expected, "{path}");
        }
        // Not taken, so not looked for.
        assert_eq!(
            fault(&[("final.fsh", "#if 0\n#include \"x\"\n#endif")]),
            None
        );
    }

    #[test]
    fn macros_and_conditions() -> Result<(), String> {
        assert_eq!(text("#define A 1 + B\n#define B A\nA")?, "1 + A");
        assert_eq!(
            text("#define F(x, y) (x*y)\nF(F(1,2), g(3,4)) F")?,
            "( ( 1 * 2 ) * g ( 3 , 4 ) ) F"
        );
        assert_eq!(text("#define J(a) tex ## a\nJ(3)")?, "tex3");
        let pick = |condition: &str| {
            text(&format!(
                "#define N 3\n#if {condition}\ny\n#else\nn\n#endif"
            ))
        };
        for yes in [
            "defined N && N > 2",
            "!defined(X) && (N % 2 == 1)",
            "N << 2 == 0xC",
            "MC_VERSION >= 10800",
            "UNKNOWN == 0",
        ] {
            assert_eq!(pick(yes)?, "y", "{yes}");
        }
        assert_eq!(pick("defined X || N == 1")?, "n");
        assert_eq!(
            text("#ifdef X\na\n#elif 1\nb\n#elif 1\nc\n#else\nd\n#endif")?,
            "b"
        );
        for bad in [
            "#if 1",
            "#endif",
            "#else",
            "#if (1\n#endif",
            "#error no",
            "#define F(x) x\nF(1",
            "#define F(x) x\nF(1, 2)",
        ] {
            assert!(text(bad).is_err(), "{bad}");
        }
        let bomb: String = (1..40)
            .map(|n| format!("#define M{n} M{0} M{0}\n", n - 1))
            .collect();
        assert!(text(&format!("{bomb}M39")).is_err());
        Ok(())
    }

    #[test]
    fn options_are_found_and_changed() -> Result<(), String> {
        let source = "#define ON\n//#define OFF\n#define SIZE 2 // [1 2 4]\n\
            const float sunPath = 0.5; // [0.0 0.5]\n#ifdef ON\non\n#endif\n#ifdef OFF\noff\n#endif\nSIZE sunPath";
        let files = [
            ("final.fsh", source),
            (
                "lib.glsl",
                "#ifndef LIB\n#define LIB\n#define PLAIN 3\n#endif",
            ),
        ];
        let options = scan_options(&PackFiles::from_texts(&files));
        let found: Vec<_> = options
            .values()
            .map(|option| (option.name.as_str(), option.default.as_str()))
            .collect();
        let expected = [
            ("OFF", "false"),
            ("ON", "true"),
            ("SIZE", "2"),
            ("sunPath", "0.5"),
        ];
        assert_eq!(found, expected);
        assert_eq!(options["SIZE"].values, ["1", "2", "4"]);
        let chosen = [
            ("ON", "false"),
            ("OFF", "true"),
            ("SIZE", "4"),
            ("sunPath", "0.0"),
        ];
        let (text, _) = run(&files, &chosen).map_err(|fault| fault.message)?;
        assert_eq!(text, "const float sunPath = 0.0; off 4 sunPath");
        Ok(())
    }
}
