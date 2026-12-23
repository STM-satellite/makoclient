//! Includes, macros and conditions, and which file a program is in.
//!
//! The result is a token stream in which every token knows its original file and line, so later steps can move
//! code around without losing track of where an error belongs.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use crate::error::{Fault, SourceErrorKind};
use crate::files::{PackFiles, resolve};
use crate::layout::{OptionValues, RENDER_STAGES};
use crate::lex::{Hide, Kind, Token, lex, lex_limited};
use crate::options::{OptionDef, OptionKind, apply_options, word};
use crate::properties::Properties;

/// Enough for the largest packs; stops includes and macros that double forever.
const MAX_TOKENS: usize = 2_000_000;
// Per translation unit (or property file). Charge repeated reads, including whitespace,
// and intermediate macro results, not just tokens that survive the last expansion.
const MAX_EXPANDED_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOKEN_BYTES: usize = 64 * 1024;
const MAX_INCLUDES: usize = 4096;
/// When the budget of the whole pack ([`crate::budget`]) runs out, not that of one file.
const PACK_TOO_LARGE: &str = "the code of all programs together is too large";
const MAX_PARAMETERS: usize = 128;
const MAX_INCLUDE_DEPTH: usize = 64;
const MAX_NESTING: usize = 64;
const MACROS: [(&str, &str); 3] = [
    ("MC_VERSION", "10809"),
    ("MC_GL_VERSION", "330"),
    ("MC_GLSL_VERSION", "330"),
];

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
    /// The tokens made and the bytes read on the way, counting every include and macro again.
    pub work: (usize, usize),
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
    bytes: usize,
    includes: usize,
    /// [`MAX_TOKENS`], or less if the whole pack has less left.
    max_tokens: usize,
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
            bytes: 0,
            includes: 0,
            max_tokens: MAX_TOKENS,
        };
        for (name, value) in MACROS {
            this.define(name, value);
        }
        for (name, stage) in RENDER_STAGES {
            this.define(name, &(*stage as u32).to_string());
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

    fn spend(&mut self, tokens: usize, bytes: usize, at: &Token) -> Outcome<()> {
        let file_room = MAX_TOKENS.saturating_sub(self.spent);
        if tokens > file_room || bytes > MAX_EXPANDED_BYTES - self.bytes {
            return self.bad(at, "the shader is too large after includes and macros");
        }
        if tokens > self.max_tokens.saturating_sub(self.spent) {
            return self.bad(at, PACK_TOO_LARGE);
        }
        self.spent += tokens;
        self.bytes += bytes;
        Ok(())
    }

    fn limit_error(&self, file: u32, line: u32) -> Fault {
        Fault {
            kind: SourceErrorKind::Preprocess,
            file: self.names.get(file as usize).cloned().unwrap_or_default(),
            line: Some(line),
            message: "source or token exceeds preprocessing limits".to_owned(),
        }
    }

    fn read(&mut self, text: &str, file: u32, line: u32) -> Outcome<Vec<Token>> {
        if text.len() > MAX_EXPANDED_BYTES - self.bytes {
            return Err(self.limit_error(file, line));
        }
        let tokens = lex_limited(
            text,
            file,
            line,
            self.max_tokens.saturating_sub(self.spent),
            MAX_TOKEN_BYTES,
        )
        .ok_or_else(|| {
            // Within what one file may have, only the budget of the whole pack can have run out.
            let file_room = MAX_TOKENS.saturating_sub(self.spent);
            let pack = self.max_tokens < MAX_TOKENS
                && lex_limited(text, file, line, file_room, MAX_TOKEN_BYTES).is_some();
            match pack {
                true => Fault {
                    message: PACK_TOO_LARGE.to_owned(),
                    ..self.limit_error(file, line)
                },
                false => self.limit_error(file, line),
            }
        })?;
        self.spent += tokens.len();
        self.bytes += text.len();
        Ok(tokens)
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
        let file = index as u32;
        let source = self.files.get(path).unwrap_or("");
        let text = apply_options(source, self.chosen, MAX_EXPANDED_BYTES - self.bytes)
            .ok_or_else(|| self.limit_error(file, 1))?;
        let tokens = self.read(&text, file, 1)?;
        self.bytes += source.len().saturating_sub(text.len());
        self.stack.push(path.to_owned());
        self.source(tokens)?;
        self.stack.pop();
        Ok(())
    }

    fn source(&mut self, tokens: Vec<Token>) -> Outcome<()> {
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
                    if version.kind != Kind::Number {
                        return self.bad(hash, "#version needs a number");
                    }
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
            if named.clone().count() > MAX_PARAMETERS {
                return self.bad(hash, "too many macro parameters");
            }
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
        if self.includes >= MAX_INCLUDES {
            return Err(self.fault(kind, hash, "too many includes"));
        }
        self.includes += 1;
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
                self.spend(1, line.len(), &token)?;
                out.push(Token::new(Kind::Number, &line, &token));
                continue;
            }
            if token.is("__VERSION__") {
                self.spend(1, self.version.len(), &token)?;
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
            if depth >= MAX_NESTING {
                return self.bad(&token, "macros are nested too deeply");
            }
            // Even pastes or copies of empty arguments cost a pass through the body.
            self.spend(found.body.len() + 1, 0, &token)?;
            let filled = self.fill(&token, &found, &args, depth)?;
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
                if args.len() >= MAX_PARAMETERS {
                    return self.bad(name, "too many macro arguments");
                }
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
                depth: outer.as_ref().map_or(1, |hide| hide.depth + 1),
                outer: outer.clone(),
            }))
        };
        let params = found.params.as_deref().unwrap_or_default();
        let mut expanded: Vec<Option<Vec<Token>>> = vec![None; args.len()];
        let mut out: Vec<Token> = Vec::new();
        let mut paste = false;
        for (at, token) in found.body.iter().enumerate() {
            if token.is("##") {
                paste = true;
                continue;
            }
            let pastes = paste || found.body.get(at + 1).is_some_and(|next| next.is("##"));
            let param = params.iter().position(|param| *param == token.text);
            let mut piece = match param.and_then(|param| Some((param, args.get(param)?))) {
                Some((_, arg)) if pastes => {
                    self.spend(arg.len(), 0, call)?;
                    arg.clone()
                }
                Some((param, arg)) => {
                    let Some(slot) = expanded.get_mut(param) else {
                        return self.bad(call, "missing argument");
                    };
                    if slot.is_none() {
                        // Charge before copying: nested calls otherwise retain a copy per level.
                        self.spend(arg.len(), 0, call)?;
                        *slot = Some(self.expand(arg.clone(), depth + 1)?);
                    }
                    let tokens = slot.as_deref().unwrap_or_default();
                    self.spend(tokens.len(), 0, call)?;
                    tokens.to_vec()
                }
                None => {
                    let mut token = token.clone();
                    (token.file, token.line) = (call.file, call.line);
                    token.hide = call.hide.clone();
                    vec![token]
                }
            };
            for token in &mut piece {
                self.spend(0, token.text.len(), call)?;
                // Object-like expansion uses an iterative stack, but dropping the Rc chain recurses.
                if token
                    .hide
                    .as_ref()
                    .is_some_and(|hide| hide.depth >= MAX_NESTING)
                {
                    return self.bad(call, "macros are nested too deeply");
                }
                token.hide = hide(&token.hide);
                token.first = false;
            }
            if std::mem::take(&mut paste)
                && let Some(last) = out.last_mut()
                && !piece.is_empty()
            {
                let next = piece.remove(0);
                let bytes = last.text.len() + next.text.len();
                if bytes > MAX_TOKEN_BYTES {
                    return self.bad(call, "pasted token is too long");
                }
                self.spend(0, bytes, call)?;
                // Do not let a pasted operator chain masquerade as one token in check_nesting.
                let joined = format!("{}{}", last.text, next.text);
                let parsed = lex(&joined, last.file, last.line);
                let [single] = parsed.as_slice() else {
                    return self.bad(call, "invalid token paste");
                };
                if single.kind == Kind::Comment || *single.text != joined {
                    return self.bad(call, "invalid token paste");
                }
                last.kind = single.kind;
                last.text = single.text.clone();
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
        // Only recurse for a tighter RHS, not once per precedence level per '('.
        let mut left = self.unary()?;
        while let Some(token) = self.tokens.get(self.at) {
            let operator = &*token.text;
            let Some(precedence) = OPERATORS.iter().position(|ops| ops.contains(&operator)) else {
                break;
            };
            if precedence < level {
                break;
            }
            self.at += 1;
            self.depth += 1;
            let right = self.binary(precedence + 1)?;
            self.depth -= 1;
            let shift = right.clamp(0, 63) as u32;
            left = match operator {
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
        if self.depth >= MAX_NESTING {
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

/// The file of a program. A dimension's own folder (`world-1/`) comes before the root, and without a dimension
/// the root comes before the overworld's.
pub(crate) fn program_path(
    files: &PackFiles,
    dimension: Option<i32>,
    name: &str,
    extension: &str,
) -> Option<String> {
    let root = format!("{name}.{extension}");
    let below = format!("world{}/{root}", dimension.unwrap_or(0));
    let paths = match dimension {
        Some(_) => [below, root],
        None => [root, below],
    };
    paths.into_iter().find(|path| files.get(path).is_some())
}

/// Whether the pack wants a program to run, by `program.<name>.enabled` and by the profile that is on.
pub(crate) fn program_enabled(
    properties: &Properties,
    defs: &BTreeMap<String, OptionDef>,
    values: &OptionValues,
    dimension: Option<i32>,
    name: &str,
) -> bool {
    let below = dimension.map(|dimension| format!("world{dimension}/{name}"));
    let names = || below.as_deref().into_iter().chain([name]);
    let profile = properties
        .current_profile(defs, values)
        .and_then(|profile| properties.profiles.get(profile));
    let disabled = profile.is_some_and(|profile| {
        let mut disabled = profile.disabled_programs.iter();
        disabled.any(|program| names().any(|name| name == program))
    });
    !disabled
        && names()
            .find_map(|name| properties.program_enabled(name, defs, values))
            .unwrap_or(true)
}

#[cfg(test)]
pub(crate) fn preprocess(
    files: &PackFiles,
    path: &str,
    chosen: &BTreeMap<String, String>,
) -> Result<Preprocessed, Fault> {
    preprocess_within(files, path, chosen, MAX_TOKENS)
}

/// [`preprocess`] with at most `max_tokens` of work, if that is less than [`MAX_TOKENS`]: what the whole pack
/// has left.
pub(crate) fn preprocess_within(
    files: &PackFiles,
    path: &str,
    chosen: &BTreeMap<String, String>,
    max_tokens: usize,
) -> Result<Preprocessed, Fault> {
    let mut this = Preprocessor::new(files, chosen);
    this.max_tokens = max_tokens.min(MAX_TOKENS);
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
        work: (this.spent, this.bytes),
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
            OptionKind::Value => {
                let body = this.read(value, 0, 1)?;
                this.macros.insert(
                    option.name.as_str().into(),
                    Rc::new(Macro { params: None, body }),
                );
            }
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
            let tokens = this.read(line, 0, number)?;
            this.source(tokens)?;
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
    use crate::options::scan_options;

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
    fn expansion_limits() {
        let includes = "#include \"a\"\n".repeat(4097);
        assert!(run(&[("final.fsh", &includes), ("a", "")], &[]).is_err());
        let comment = format!("//{}\n", "x".repeat(60_000));
        let repeated = "#include \"a\"\n".repeat(300);
        assert!(run(&[("final.fsh", &repeated), ("a", &comment)], &[]).is_err());
        assert!(text(&"x".repeat(65_537)).is_err());
        assert!(text("#define P ! ## !\nP").is_err());
        assert!(text("#define P(a) a ## =\nP(+)").is_ok());
        let name = "x".repeat(40_000);
        assert!(text(&format!("#define A {name} ## {name}\nA")).is_err());
        assert!(text(&format!("#define A {name}\n{}", "A ".repeat(500))).is_err());
        assert!(
            text(&format!(
                "#version {}\n{}",
                "1".repeat(40_000),
                "__VERSION__ ".repeat(500)
            ))
            .is_err()
        );
    }

    #[test]
    fn deep_conditions_and_object_macros() {
        for op in ["!", "- ", "(", "1+("] {
            assert!(text(&format!("#if {}1\n#endif", op.repeat(100_000))).is_err());
        }
        assert!(text(&format!("#if {}1\nyes\n#endif", "1+".repeat(100_000))).is_ok());
        let chain: String = (0..100_000)
            .map(|i| format!("#define M{i} M{}\n", i + 1))
            .collect();
        assert!(text(&format!("{chain}M0")).is_err());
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

    #[test]
    fn render_stages_are_macros() -> Result<(), String> {
        let stages = "MC_RENDER_STAGE_NONE MC_RENDER_STAGE_TERRAIN_SOLID";
        assert_eq!(text(stages)?, "0 7");
        assert_eq!(text("#if MC_RENDER_STAGE_SUN == 3\nyes\n#endif")?, "yes");
        Ok(())
    }

    #[test]
    fn dimensions_have_their_own_programs() {
        let files = PackFiles::from_texts(&[
            ("final.fsh", ""),
            ("composite.fsh", ""),
            ("world-1/final.fsh", ""),
            ("world0/final.fsh", ""),
            ("world0/deferred.fsh", ""),
        ]);
        let path = |dimension, name| program_path(&files, dimension, name, "fsh");
        assert_eq!(
            path(Some(-1), "final").as_deref(),
            Some("world-1/final.fsh")
        );
        assert_eq!(
            path(Some(-1), "composite").as_deref(),
            Some("composite.fsh")
        );
        assert_eq!(path(Some(1), "final").as_deref(), Some("final.fsh"));
        assert_eq!(path(Some(1), "deferred"), None);
        assert_eq!(path(None, "final").as_deref(), Some("final.fsh"));
        assert_eq!(
            path(None, "deferred").as_deref(),
            Some("world0/deferred.fsh")
        );
        assert_eq!(program_path(&files, None, "final", "vsh"), None);
    }

    #[test]
    fn programs_can_be_disabled() -> Result<(), String> {
        let files = PackFiles::from_texts(&[
            ("final.fsh", "//#define BLOOM\n#define SIZE 2 // [1 2]"),
            (
                "shaders.properties",
                "program.composite1.enabled=BLOOM\nprogram.world-1/deferred.enabled=false\n\
                 profile.LOW=SIZE=1 !program.composite2\nprofile.HIGH=SIZE=2",
            ),
        ]);
        let defs = scan_options(&files);
        let enabled = |values: &[(&str, &str)], dimension, name| {
            let pairs = values.iter();
            let values: OptionValues = pairs
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect();
            let lines = property_lines(&files, "shaders.properties", &defs, &values)
                .map_err(|fault| fault.message)?;
            let properties = Properties::parse(&lines);
            Ok::<_, String>(program_enabled(
                &properties,
                &defs,
                &values,
                dimension,
                name,
            ))
        };
        assert!(!enabled(&[], None, "composite1")?);
        assert!(enabled(&[("BLOOM", "true")], None, "composite1")?);
        assert!(enabled(&[], None, "deferred")?);
        assert!(!enabled(&[], Some(-1), "deferred")?);
        assert!(enabled(&[], None, "composite2")?);
        assert!(!enabled(&[("SIZE", "1")], Some(0), "composite2")?);
        Ok(())
    }
}
