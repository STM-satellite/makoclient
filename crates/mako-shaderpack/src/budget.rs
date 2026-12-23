//! Limits for a whole pack, shared by every program of one compile.
//!
//! Each file and each program has limits of its own (see `files.rs` and `preprocess.rs`), but a pack has many
//! programs that can each stay just below them. These budgets bound what one load or compile can hold and make
//! in total, so that a malformed pack ends in a normal error instead of using all memory or time.

use crate::error::ShaderPackError;

/// Tokens that preprocessing may produce for all programs together, counting every include and macro again.
/// The most of the six packs we test with is 230,000 (MakeUp 9.6b).
pub(crate) const MAX_PACK_TOKENS: usize = 16_000_000;
/// Bytes that preprocessing may read for all programs together, counting every include again.
pub(crate) const MAX_PACK_SOURCE_BYTES: usize = 256 * 1024 * 1024;
/// Tokens kept at once: all programs are preprocessed before any is translated, since each needs the
/// settings of all. MakeUp 9.6b keeps 104,000.
pub(crate) const MAX_HELD_TOKENS: usize = 4_000_000;
/// Bytes of GLSL and WGSL that translation may write for all programs together.
pub(crate) const MAX_PACK_OUTPUT_BYTES: usize = 128 * 1024 * 1024;
/// Warnings for the whole pack. After that there is one more, which says that the rest are left out.
pub(crate) const MAX_WARNINGS: usize = 256;
/// The longest warning; longer ones are cut.
pub(crate) const MAX_WARNING_BYTES: usize = 512;
/// The settings a pack can offer.
pub(crate) const MAX_OPTIONS: usize = 8192;
/// `profile.` lines in `shaders.properties`.
pub(crate) const MAX_PROFILES: usize = 256;
/// Words of all profiles together, after profiles that bring in others are written out.
pub(crate) const MAX_PROFILE_ENTRIES: usize = 1_000_000;
/// Bytes of option names, values and disabled programs in all profiles together.
pub(crate) const MAX_PROFILE_BYTES: usize = 64 * 1024 * 1024;

/// The longest error message: it says where, it does not need to quote a whole line of the pack.
pub(crate) const MAX_ERROR_BYTES: usize = 1024;

pub(crate) const TOO_MANY_WARNINGS: &str = "there are too many warnings; the rest are left out";

/// What one compile has used so far.
#[derive(Debug, Default)]
pub(crate) struct Budget {
    tokens: usize,
    source_bytes: usize,
    held: usize,
    output: usize,
    warnings: usize,
}

fn too_large(pack: &str, what: &str) -> ShaderPackError {
    ShaderPackError::TooLarge {
        pack: pack.to_owned(),
        what: what.to_owned(),
    }
}

fn charge(spent: &mut usize, amount: usize, limit: usize) -> bool {
    match spent.checked_add(amount).filter(|total| *total <= limit) {
        Some(total) => {
            *spent = total;
            true
        }
        None => false,
    }
}

impl Budget {
    /// The work of preprocessing one program file, and the tokens it leaves, which are kept until the end.
    pub fn preprocessed(
        &mut self,
        pack: &str,
        work: (usize, usize),
        held: usize,
    ) -> Result<(), ShaderPackError> {
        let (tokens, bytes) = work;
        if !charge(&mut self.tokens, tokens, MAX_PACK_TOKENS)
            || !charge(&mut self.source_bytes, bytes, MAX_PACK_SOURCE_BYTES)
        {
            return Err(too_large(
                pack,
                "the code of all programs after includes and macros",
            ));
        }
        if !charge(&mut self.held, held, MAX_HELD_TOKENS) {
            return Err(too_large(pack, "the code that all programs keep at once"));
        }
        Ok(())
    }

    /// The tokens that preprocessing the next file may make: no more work than the pack has left, and since
    /// what a file keeps is never more than that, no more than the pack can still keep.
    pub fn tokens_left(&self) -> usize {
        let work = MAX_PACK_TOKENS.saturating_sub(self.tokens);
        work.min(MAX_HELD_TOKENS.saturating_sub(self.held))
    }

    /// GLSL or WGSL that translation wrote. `None` once the pack has written too much.
    pub fn output(&mut self, bytes: usize) -> Option<()> {
        charge(&mut self.output, bytes, MAX_PACK_OUTPUT_BYTES).then_some(())
    }

    /// The warnings of one program, as far as the pack has room for them.
    pub fn warnings(&mut self, warnings: Vec<String>) -> Vec<String> {
        let room = MAX_WARNINGS.saturating_sub(self.warnings);
        if room == 0 {
            return Vec::new();
        }
        let mut kept: Vec<String> = Vec::with_capacity(warnings.len().min(room + 1));
        for warning in warnings {
            if kept.len() == room {
                kept.push(TOO_MANY_WARNINGS.to_owned());
                self.warnings = MAX_WARNINGS;
                return kept;
            }
            if warning == TOO_MANY_WARNINGS {
                // One program ran out on its own; the pack may still have room for others.
                continue;
            }
            kept.push(warning);
        }
        self.warnings += kept.len();
        kept
    }
}

/// Adds a warning to `list`, cut to [`MAX_WARNING_BYTES`], unless it already has [`MAX_WARNINGS`]. Then it ends
/// with [`TOO_MANY_WARNINGS`] instead. `text` is only made if there is room.
pub(crate) fn warn(list: &mut Vec<String>, text: impl FnOnce() -> String) {
    match list.len() {
        full if full > MAX_WARNINGS => {}
        full if full == MAX_WARNINGS => list.push(TOO_MANY_WARNINGS.to_owned()),
        _ => list.push(shorten(text())),
    }
}

/// `text`, cut at a character boundary to at most [`MAX_WARNING_BYTES`].
pub(crate) fn shorten(text: String) -> String {
    shorten_to(text, MAX_WARNING_BYTES)
}

/// `text`, cut at a character boundary to at most `max` bytes, with `…` at the end if it was cut.
pub(crate) fn shorten_to(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max.saturating_sub('…'.len_utf8());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warnings_are_cut_and_counted_for_the_whole_pack() {
        let mut list = Vec::new();
        for n in 0..MAX_WARNINGS * 3 {
            warn(&mut list, || {
                format!("{n} {}", "é".repeat(MAX_WARNING_BYTES))
            });
        }
        assert_eq!(list.len(), MAX_WARNINGS + 1);
        assert!(list.iter().all(|text| text.len() <= MAX_WARNING_BYTES));
        assert_eq!(list.last().map(String::as_str), Some(TOO_MANY_WARNINGS));
        let mut budget = Budget::default();
        let first = budget.warnings(vec!["a".to_owned(); MAX_WARNINGS - 1]);
        assert_eq!(first.len(), MAX_WARNINGS - 1);
        let second = budget.warnings(list);
        // One more fits, then the line that says the rest are left out.
        assert_eq!(second.len(), 2);
        assert!(second.first().is_some_and(|text| text.starts_with("0 ")));
        assert_eq!(second.last().map(String::as_str), Some(TOO_MANY_WARNINGS));
        assert!(budget.warnings(vec!["late".to_owned()]).is_empty());
    }
}
