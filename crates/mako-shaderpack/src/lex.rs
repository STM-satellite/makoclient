//! Splits GLSL into tokens that remember which line of which file they came from.

use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Ident,
    Number,
    Str,
    Punct,
    Comment,
    /// Finished GLSL put in by the translator.
    Raw,
}

/// The macros a token came out of, which must not expand in it again.
#[derive(Debug)]
pub(crate) struct Hide {
    pub name: Rc<str>,
    pub depth: usize,
    pub outer: Option<Rc<Hide>>,
}

#[derive(Debug, Clone)]
pub(crate) struct Token {
    pub kind: Kind,
    pub text: Rc<str>,
    pub file: u32,
    pub line: u32,
    /// The first token of its line, so a `#` here starts a directive.
    pub first: bool,
    pub space: bool,
    pub hide: Option<Rc<Hide>>,
}

impl Token {
    pub fn new(kind: Kind, text: &str, at: &Token) -> Self {
        Self {
            kind,
            text: text.into(),
            file: at.file,
            line: at.line,
            first: false,
            space: true,
            hide: None,
        }
    }

    pub fn is(&self, text: &str) -> bool {
        &*self.text == text && matches!(self.kind, Kind::Punct | Kind::Ident)
    }

    pub fn is_ident(&self) -> bool {
        self.kind == Kind::Ident
    }

    pub fn hidden(&self, name: &str) -> bool {
        let mut hide = self.hide.as_ref();
        while let Some(at) = hide {
            if &*at.name == name {
                return true;
            }
            hide = at.outer.as_ref();
        }
        false
    }
}

const PUNCTS: [&str; 24] = [
    "<<=", ">>=", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "&&", "||", "^^",
    "==", "!=", "<=", ">=", "<<", ">>", "##", "\\\n", "\\\r\n",
];

fn length(text: &str, mut part: impl FnMut(char) -> bool) -> usize {
    text.find(|c| !part(c)).unwrap_or(text.len())
}

fn number_length(text: &str) -> usize {
    let hex = text.starts_with("0x") || text.starts_with("0X");
    let mut previous = ' ';
    length(text, |c| {
        let exponent = !hex && matches!(previous, 'e' | 'E') && matches!(c, '+' | '-');
        previous = c;
        exponent || c == '.' || c == '_' || c.is_ascii_alphanumeric()
    })
}

pub(crate) fn lex(source: &str, file: u32, first_line: u32) -> Vec<Token> {
    lex_limited(source, file, first_line, usize::MAX, usize::MAX).unwrap_or_default()
}

/// Stop before allocating a token outside either limit, even on punctuation-only input.
pub(crate) fn lex_limited(
    source: &str,
    file: u32,
    first_line: u32,
    count: usize,
    bytes: usize,
) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut rest = source;
    let mut line = first_line;
    let (mut first, mut space) = (true, false);
    while let Some(c) = rest.chars().next() {
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        let (kind, len) = if c == '\n' {
            line += 1;
            (first, space) = (true, false);
            rest = rest.get(1..).unwrap_or("");
            continue;
        } else if c.is_whitespace() || c == '\u{feff}' {
            space = true;
            rest = rest.get(c.len_utf8()..).unwrap_or("");
            continue;
        } else if rest.starts_with("//") {
            (Kind::Comment, length(rest, |c| c != '\n'))
        } else if rest.starts_with("/*") {
            let end = rest.get(2..).and_then(|body| body.find("*/"));
            (Kind::Comment, end.map_or(rest.len(), |end| end + 4))
        } else if c == '_' || c.is_ascii_alphabetic() {
            let word = |c: char| c == '_' || c.is_ascii_alphanumeric();
            (Kind::Ident, length(rest, word))
        } else if digit(Some(c)) || (c == '.' && digit(rest.chars().nth(1))) {
            (Kind::Number, number_length(rest))
        } else if c == '"' {
            let body = rest.get(1..).unwrap_or("");
            let len = length(body, |c| c != '"' && c != '\n');
            let closed = body.get(len..).is_some_and(|end| end.starts_with('"'));
            (Kind::Str, len + 1 + usize::from(closed))
        } else {
            let known = PUNCTS.iter().find(|punct| rest.starts_with(**punct));
            (Kind::Punct, known.map_or(c.len_utf8(), |punct| punct.len()))
        };
        let (text, tail) = rest.split_at(len);
        rest = tail;
        if text.starts_with('\\') && text.ends_with('\n') {
            line += 1;
            space = true;
            continue;
        }
        if tokens.len() >= count || text.len() > bytes {
            return None;
        }
        tokens.push(Token {
            kind,
            text: text.into(),
            file,
            line,
            first,
            space,
            hide: None,
        });
        if kind == Kind::Comment {
            line += text.matches('\n').count() as u32;
            space = true;
        } else {
            (first, space) = (false, false);
        }
    }
    Some(tokens)
}

/// The text of the tokens, and where each of its lines came from.
pub(crate) fn render(tokens: &[Token]) -> (String, Vec<(u32, u32)>) {
    let mut text = String::new();
    let mut lines: Vec<(u32, u32)> = Vec::new();
    let mut previous: Option<&Token> = None;
    for token in tokens {
        let at = (token.file, token.line);
        if lines.last() != Some(&at) {
            if previous.is_some() {
                text.push('\n');
            }
            lines.push(at);
        } else if let Some(previous) = previous {
            let wordy = |token: &Token| token.kind != Kind::Punct;
            let made = previous.hide.is_some() || token.hide.is_some();
            if token.space || made || (wordy(previous) && wordy(token)) {
                text.push(' ');
            }
        }
        text.push_str(&token.text);
        previous = Some(token);
    }
    text.push('\n');
    (text, lines)
}
