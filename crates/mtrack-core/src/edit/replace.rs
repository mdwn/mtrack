// Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
//
// This program is free software: you can redistribute it and/or modify it under
// the terms of the GNU General Public License as published by the Free Software
// Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License along with
// this program. If not, see <https://www.gnu.org/licenses/>.
//
//! A file's text changed by naming the text to replace and its replacement,
//! as an assistant edits: MCP's `patch_*` tools and a hub's edits take it.
//! It changes text only. Whether the result is still a light show, a song or
//! a playlist is the save's to check, which takes the new text whole.

/// One replacement: `old` for `new`, at its one occurrence, or at every one
/// when `all`. Asking for one occurrence of text that occurs more than once
/// is refused, so that the edit lands where it was meant to: the caller adds
/// the text around it until it is unique.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replace {
    pub old: String,
    pub new: String,
    pub all: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReplaceError {
    #[error("the text to replace is empty")]
    Empty,
    #[error("the text to replace and its replacement are the same")]
    Unchanged,
    #[error("the text to replace is not in the file")]
    NotFound,
    #[error(
        "the text to replace occurs {0} times; add the text around it until it occurs once, \
         or replace every occurrence"
    )]
    Ambiguous(usize),
}

impl Replace {
    /// `text` with the replacement made.
    pub fn apply(&self, text: &str) -> Result<String, ReplaceError> {
        if self.old.is_empty() {
            return Err(ReplaceError::Empty);
        }
        if self.old == self.new {
            return Err(ReplaceError::Unchanged);
        }
        match text.matches(self.old.as_str()).count() {
            0 => Err(ReplaceError::NotFound),
            1 => Ok(text.replacen(&self.old, &self.new, 1)),
            _ if self.all => Ok(text.replace(&self.old, &self.new)),
            n => Err(ReplaceError::Ambiguous(n)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replace(old: &str, new: &str, all: bool) -> Replace {
        Replace {
            old: old.to_string(),
            new: new.to_string(),
            all,
        }
    }

    #[test]
    fn one_occurrence_is_replaced() {
        assert_eq!(
            replace("blue", "red", false).apply("wash: blue\nspot: green\n"),
            Ok("wash: red\nspot: green\n".to_string())
        );
    }

    #[test]
    fn text_occurring_twice_is_refused_unless_every_occurrence_is_asked_for() {
        let text = "a: blue\nb: blue\n";
        assert_eq!(
            replace("blue", "red", false).apply(text),
            Err(ReplaceError::Ambiguous(2))
        );
        assert_eq!(
            replace("blue", "red", true).apply(text),
            Ok("a: red\nb: red\n".to_string())
        );
    }

    #[test]
    fn every_occurrence_of_text_occurring_once_is_that_one() {
        assert_eq!(
            replace("blue", "red", true).apply("a: blue\n"),
            Ok("a: red\n".to_string())
        );
    }

    #[test]
    fn missing_empty_and_unchanged_text_is_refused() {
        assert_eq!(
            replace("amber", "red", false).apply("a: blue\n"),
            Err(ReplaceError::NotFound)
        );
        assert_eq!(
            replace("", "red", true).apply("a: blue\n"),
            Err(ReplaceError::Empty)
        );
        assert_eq!(
            replace("blue", "blue", false).apply("a: blue\n"),
            Err(ReplaceError::Unchanged)
        );
    }

    #[test]
    fn a_replacement_containing_the_text_replaces_only_what_was_there() {
        assert_eq!(
            replace("ab", "abab", true).apply("ab ab"),
            Ok("abab abab".to_string())
        );
    }
}
