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
//! A song's operations: a section added, changed or taken out; the tempo
//! map set or taken out; a palette override set or taken out.
//!
//! Each works on the text of a song's `song.yaml` and changes only the part
//! of it the operation is about: the rest of the file, its comments, its
//! order and its spacing, is left as it was written. A section or an
//! override is changed in place among the others; what an operation writes
//! anew is written as mtrack writes YAML, a section's and a tempo map's
//! fields in the order their types declare them. Each answers its inverse,
//! which, applied to the result, gives back the text it was applied to.
//!
//! An operation names a section by its place among the song's sections as
//! written, and an override by its palette slot.
//!
//! What an operation does not do is decide whether the song still loads:
//! [`checked`] says that, as mtrack checks a song before it saves one. Each
//! does check that the file reads afterwards as the song it meant to make,
//! and is refused when it would not.

use std::collections::BTreeMap;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use yaml_rust2::{Yaml, YamlEmitter};

use crate::config::{Section, Song, TempoConfig};

use super::Operation;

/// The song's operations, by name.
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "song.insert_section",
        area: "song",
    },
    Operation {
        name: "song.remove_section",
        area: "song",
    },
    Operation {
        name: "song.replace_section",
        area: "song",
    },
    Operation {
        name: "song.set_tempo",
        area: "song",
    },
    Operation {
        name: "song.set_palette_color",
        area: "song",
    },
];

/// One edit of a song's `song.yaml`.
///
/// `text`, where an operation has it, is the part of the file it puts, as
/// it was written: an inverse carries it, so that what it puts back is
/// what was there, comments and all. Without it, the part is written as
/// mtrack writes it. `was`, likewise only an inverse's, is the whole of
/// the song's `sections:`, `tempo:` or `palette:` as it was, when putting
/// back the one part would not give back the file: where the operation
/// had to write them anew (they were written inline, `sections: [...]`,
/// or not there at all, which `was` gives as empty).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SongOp {
    /// `section` put at place `at` among the song's sections (after the
    /// last, when `at` is their number).
    InsertSection {
        at: usize,
        section: Section,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The section at place `section` taken out, with the comments written
    /// above it. The last taken out leaves `sections: []`.
    RemoveSection {
        section: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The section at place `section` made `with`.
    ReplaceSection {
        section: usize,
        with: Section,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The song's tempo map made `tempo`, or taken out (`None`), when the
    /// beat grid comes from the click track. A tempo map put where there
    /// was none goes before the part of the file `before` names, when it
    /// names one there, or after the file's last part. Taken out, it goes
    /// with the comments written just above it.
    SetTempo {
        tempo: Option<TempoConfig>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
    },
    /// The palette slot `slot` played in `color` for this song, over the
    /// colour its shows give it, or as they give it (`None`).
    SetPaletteColor {
        slot: String,
        color: Option<String>,
        /// Where among the overrides, as written, one the song has not got
        /// goes: an inverse's, which puts it back where it was. Without it,
        /// last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
}

impl SongOp {
    /// Its name, as [`OPERATIONS`] lists it.
    pub fn name(&self) -> &'static str {
        match self {
            SongOp::InsertSection { .. } => "song.insert_section",
            SongOp::RemoveSection { .. } => "song.remove_section",
            SongOp::ReplaceSection { .. } => "song.replace_section",
            SongOp::SetTempo { .. } => "song.set_tempo",
            SongOp::SetPaletteColor { .. } => "song.set_palette_color",
        }
    }

    /// The part of the file it edits: `sections`, `tempo` or `palette`.
    fn key(&self) -> &'static str {
        match self {
            SongOp::InsertSection { .. }
            | SongOp::RemoveSection { .. }
            | SongOp::ReplaceSection { .. } => "sections",
            SongOp::SetTempo { .. } => "tempo",
            SongOp::SetPaletteColor { .. } => "palette",
        }
    }

    fn was(&self) -> Option<&str> {
        match self {
            SongOp::InsertSection { was, .. }
            | SongOp::RemoveSection { was, .. }
            | SongOp::ReplaceSection { was, .. }
            | SongOp::SetPaletteColor { was, .. } => was.as_deref(),
            SongOp::SetTempo { .. } => None,
        }
    }

    fn set_was(&mut self, block: String) {
        match self {
            SongOp::InsertSection { was, .. }
            | SongOp::RemoveSection { was, .. }
            | SongOp::ReplaceSection { was, .. }
            | SongOp::SetPaletteColor { was, .. } => *was = Some(block),
            // A tempo map is put back whole, `text`.
            SongOp::SetTempo { .. } => {}
        }
    }
}

/// What applying an operation did.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    /// The operation that takes it back, applied to the text as it now is.
    pub inverse: SongOp,
}

/// Why an operation could not be applied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpError {
    #[error("the song's file does not read as a song: {0}")]
    Unreadable(String),
    #[error("the song has no section {0}")]
    NoSection(usize),
    #[error("a section cannot go at {0}: the song has fewer sections than that")]
    SectionOutOfRange(usize),
    #[error("{0:?} is not a palette slot's name")]
    BadSlot(String),
    #[error("the song's {0} could not be written: {1}")]
    Unwritable(&'static str, String),
    #[error("the song's {0} are written in a way this edit would not read back as it meant")]
    NotAsMeant(&'static str),
}

/// Applies `op` to `text`, a song's `song.yaml`, and answers its inverse.
/// `text` is left as it was when the operation is refused.
pub fn apply(text: &mut String, op: &SongOp) -> Result<Applied, OpError> {
    let before = read(text)?;
    let (edited, inverse) = edit(text, &before, op)?;
    // Taken back, the file is the one it was; when putting the one part
    // back would not give that, the inverse puts back the whole of the
    // part of the file, as it was.
    let mut inverse = inverse;
    let back = read(&edited).and_then(|after| edit(&edited, &after, &inverse).map(|(t, _)| t));
    if back.ok().as_deref() != Some(text.as_str()) {
        inverse.set_was(
            blocks(text)
                .into_iter()
                .find(|b| b.key == op.key())
                .map(|b| text[b.span].to_string())
                .unwrap_or_default(),
        );
    }
    *text = edited;
    Ok(Applied { inverse })
}

/// The song `text` is, when mtrack would save it: read as mtrack reads a
/// song, and checked as it checks one before a save. What is wrong with
/// it, when it would not.
pub fn checked(text: &str) -> Result<Song, Vec<String>> {
    let song = read(text).map_err(|e| vec![e.to_string()])?;
    song.validate()?;
    Ok(song)
}

/// `text` read as a song, as mtrack reads one, unchecked: what an editor
/// shows of a song, and what its operations' places are places in, even
/// when [`checked`] would say something is wrong with it.
pub fn read(text: &str) -> Result<Song, OpError> {
    ::config::Config::builder()
        .add_source(::config::File::from_str(text, ::config::FileFormat::Yaml))
        .build()
        .and_then(|c| c.try_deserialize::<Song>())
        .map_err(|e| OpError::Unreadable(e.to_string()))
}

/// The text `op` makes of `text` (which reads as `song`), and its inverse.
fn edit(text: &str, song: &Song, op: &SongOp) -> Result<(String, SongOp), OpError> {
    // A file whose last line has no line break is edited as though it had
    // one, and given back without it.
    let unended = !text.is_empty() && !text.ends_with('\n');
    let ended;
    let text = if unended {
        ended = format!("{text}\n");
        &ended
    } else {
        text
    };
    let key = op.key();
    let mut edited = match op.was() {
        Some(was) => put_block(text, key, was),
        None => text.to_string(),
    };
    let (expected, inverse) = match op {
        SongOp::InsertSection {
            at,
            section,
            text: given,
            was,
        } => {
            let mut sections = song.sections().to_vec();
            if *at > sections.len() {
                return Err(OpError::SectionOutOfRange(*at));
            }
            sections.insert(*at, section.clone());
            if was.is_none() {
                let entry = match given {
                    Some(given) => given.clone(),
                    None => entry_text(section, key)?,
                };
                edited = insert_entry(&edited, key, Kind::Sequence, *at, &entry)
                    .map_or_else(|| rewrite_sections(&edited, &sections), Ok)?;
            }
            (
                serde_json::to_value(&sections),
                SongOp::RemoveSection {
                    section: *at,
                    was: None,
                },
            )
        }
        SongOp::RemoveSection { section, was } => {
            let mut sections = song.sections().to_vec();
            if *section >= sections.len() {
                return Err(OpError::NoSection(*section));
            }
            let old = sections.remove(*section);
            let mut taken = None;
            if was.is_none() {
                edited = match remove_entry(&edited, key, Kind::Sequence, *section) {
                    Some((rest, entry)) => {
                        taken = Some(entry);
                        rest
                    }
                    None => rewrite_sections(&edited, &sections)?,
                };
            }
            (
                serde_json::to_value(&sections),
                SongOp::InsertSection {
                    at: *section,
                    section: old,
                    text: taken,
                    was: None,
                },
            )
        }
        SongOp::ReplaceSection {
            section,
            with,
            text: given,
            was,
        } => {
            let mut sections = song.sections().to_vec();
            let Some(slot) = sections.get_mut(*section) else {
                return Err(OpError::NoSection(*section));
            };
            let old = std::mem::replace(slot, with.clone());
            let mut taken = None;
            if was.is_none() {
                let entry = match given {
                    Some(given) => given.clone(),
                    None => entry_text(with, key)?,
                };
                edited = match replace_entry(&edited, key, Kind::Sequence, *section, &entry) {
                    Some((rest, entry)) => {
                        taken = Some(entry);
                        rest
                    }
                    None => rewrite_sections(&edited, &sections)?,
                };
            }
            (
                serde_json::to_value(&sections),
                SongOp::ReplaceSection {
                    section: *section,
                    with: old,
                    text: taken,
                    was: None,
                },
            )
        }
        SongOp::SetTempo {
            tempo,
            text: given,
            before,
        } => {
            let found = blocks(&edited);
            let at = found.iter().position(|b| b.key == key);
            let (old_text, next);
            match (tempo, at) {
                (None, Some(i)) => {
                    // Taken out with the comments written just above it and
                    // the blank lines after it, which come back with it,
                    // before the part of the file after it.
                    let start = comments_above(&edited, found[i].span.start);
                    let end = blanks_after(&edited, found[i].span.end);
                    old_text = Some(edited[start..end].to_string());
                    next = found.get(i + 1).map(|b| b.key.clone());
                    edited = format!("{}{}", &edited[..start], &edited[end..]);
                }
                (None, None) => (old_text, next) = (None, None),
                (Some(tempo), Some(i)) => {
                    let span = found[i].span.clone();
                    old_text = Some(edited[span.clone()].to_string());
                    next = None;
                    let mut block = match given {
                        Some(given) => given.clone(),
                        None => block_text(key, tempo)?,
                    };
                    if !block.ends_with('\n') {
                        block.push('\n');
                    }
                    edited.replace_range(span, &block);
                }
                (Some(tempo), None) => {
                    (old_text, next) = (None, None);
                    let block = match given {
                        Some(given) => given.clone(),
                        None => block_text(key, tempo)?,
                    };
                    // Before the part `before` names, its comments above it;
                    // or after the file's last part, before any comments
                    // the file ends with.
                    let place = match before
                        .as_deref()
                        .and_then(|name| found.iter().find(|b| b.key == name))
                    {
                        Some(b) => comments_above(&edited, b.span.start),
                        None => found.last().map_or(edited.len(), |b| b.span.end),
                    };
                    edited.insert_str(place, &block);
                }
            }
            (
                serde_json::to_value(tempo),
                SongOp::SetTempo {
                    tempo: song.tempo().cloned(),
                    text: old_text,
                    before: next,
                },
            )
        }
        SongOp::SetPaletteColor {
            slot,
            color,
            at: given_at,
            text: given,
            was,
        } => {
            if slot.trim().is_empty() || slot.contains(['\n', '\r']) {
                return Err(OpError::BadSlot(slot.clone()));
            }
            let mut palette = song.palette().clone();
            let old = match color {
                Some(color) => palette.insert(slot.clone(), color.clone()),
                None => palette.remove(slot),
            };
            let mut taken = None;
            let mut taken_at = None;
            if was.is_none() {
                let place = palette_place(&edited, slot);
                let entry = match (color, given) {
                    (None, _) => None,
                    (Some(_), Some(given)) => Some(given.clone()),
                    (Some(color), None) => Some(entry_text(&BTreeMap::from([(slot, color)]), key)?),
                };
                let done = match (place, entry) {
                    (Some(Some(at)), Some(entry)) => {
                        replace_entry(&edited, key, Kind::Mapping, at, &entry)
                            .map(|(rest, was)| (rest, Some(was)))
                    }
                    (Some(Some(at)), None) => {
                        taken_at = Some(at);
                        remove_entry(&edited, key, Kind::Mapping, at)
                            .map(|(rest, was)| (rest, Some(was)))
                    }
                    (Some(None), Some(entry)) => {
                        let count = entries(&edited, key, Kind::Mapping).map_or(0, |e| e.len());
                        let at = given_at.map_or(count, |at| at.min(count));
                        insert_entry(&edited, key, Kind::Mapping, at, &entry)
                            .map(|rest| (rest, None))
                    }
                    (Some(None), None) => Some((edited.clone(), None)),
                    (None, _) => None,
                };
                edited = match done {
                    Some((rest, was)) => {
                        taken = was;
                        rest
                    }
                    None => rewrite_palette(&edited, &palette)?,
                };
            }
            (
                serde_json::to_value(&palette),
                SongOp::SetPaletteColor {
                    slot: slot.clone(),
                    at: taken_at,
                    color: old,
                    text: taken,
                    was: None,
                },
            )
        }
    };
    // The file reads back as the song meant: the part edited as the
    // operation says, and the rest as it was.
    let expected = expected.map_err(|e| OpError::Unwritable(key, e.to_string()))?;
    let mut want =
        serde_json::to_value(song).map_err(|e| OpError::Unwritable(key, e.to_string()))?;
    let got = read(&edited)
        .ok()
        .and_then(|after| serde_json::to_value(after).ok());
    if let Some(fields) = want.as_object_mut() {
        // A song leaves out an empty palette and no tempo map when it is
        // written; its sections it writes, empty or not.
        let left_out = expected.is_null() || expected.as_object().is_some_and(|o| o.is_empty());
        if left_out {
            fields.remove(key);
        } else {
            fields.insert(key.to_string(), expected);
        }
    }
    if got.as_ref() != Some(&want) {
        return Err(OpError::NotAsMeant(key));
    }
    if unended && edited.ends_with('\n') {
        edited.pop();
    }
    Ok((edited, inverse))
}

/// A part of a song's file: a key written at the start of a line, and what
/// is written under it.
struct Block {
    key: String,
    /// From the start of its key's line to the end of the last line that
    /// is its, as bytes of the text. Comments and blank lines after it, at
    /// the start of the line, are the next part's.
    span: Range<usize>,
    /// Its first line's end: where what is under it starts.
    body: usize,
}

/// The text's lines, each with where it starts and its line ending.
fn lines(text: &str) -> Vec<(usize, &str)> {
    let mut at = 0;
    text.split_inclusive('\n')
        .map(|line| {
            let start = at;
            at += line.len();
            (start, line)
        })
        .collect()
}

fn is_blank_or_comment(line: &str) -> bool {
    let t = line.trim_start();
    t.is_empty() || t.starts_with('#')
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// The key a line starts a part of the file with, when it does.
fn top_key(line: &str) -> Option<String> {
    if line.starts_with([' ', '\t', '#', '-', '\n', '\r']) || line.starts_with("...") {
        return None;
    }
    let colon = line.find(':')?;
    let key = line[..colon].trim();
    let key = key
        .strip_prefix('"')
        .and_then(|k| k.strip_suffix('"'))
        .or_else(|| key.strip_prefix('\'').and_then(|k| k.strip_suffix('\'')))
        .unwrap_or(key);
    Some(key.to_string())
}

/// Where the comment lines written just above the line at `at` start.
fn comments_above(text: &str, at: usize) -> usize {
    let mut start = at;
    for (line_start, line) in lines(&text[..at]).into_iter().rev() {
        if !line.trim_start().starts_with('#') {
            break;
        }
        start = line_start;
    }
    start
}

/// Where the blank lines after `at` end.
fn blanks_after(text: &str, at: usize) -> usize {
    let mut end = at;
    for (_, line) in lines(&text[at..]) {
        if !line.trim().is_empty() {
            break;
        }
        end += line.len();
    }
    end
}

/// The file's parts, in order.
fn blocks(text: &str) -> Vec<Block> {
    let lines = lines(text);
    let mut found: Vec<Block> = Vec::new();
    // The end of the last line that belongs to the part being read.
    let mut end = 0;
    for (start, line) in &lines {
        if let Some(key) = top_key(line) {
            if let Some(last) = found.last_mut() {
                last.span.end = end;
            }
            end = start + line.len();
            found.push(Block {
                key,
                span: *start..end,
                body: end,
            });
        } else if !found.is_empty() && (indent(line) > 0 || !is_blank_or_comment(line)) {
            // A comment or a blank line at the start of a line is the
            // part's only when more of it comes after.
            end = start + line.len();
        }
    }
    if let Some(last) = found.last_mut() {
        last.span.end = end;
    }
    found
}

/// What a part holds, written a line an entry: a list (`- …`) or a map
/// (`key: …`).
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Sequence,
    Mapping,
}

/// An entry of a part: from the comments written above it to the end of its
/// last line, and where its own first line is.
struct Entry {
    span: Range<usize>,
    head: usize,
}

/// The entries of the part `key` of the file, each written on lines of its
/// own under it; `None` when the part is not there or is written otherwise
/// (inline, `key: [...]`), which an edit then writes anew.
fn entries(text: &str, key: &str, kind: Kind) -> Option<Vec<Entry>> {
    let block = blocks(text).into_iter().find(|b| b.key == key)?;
    let head = &text[block.span.start..block.body];
    let after = head[head.find(':')? + 1..].trim();
    if !(after.is_empty() || after.starts_with('#')) {
        return None;
    }
    let body = lines(&text[block.body..block.span.end]);
    let mut item = None;
    let mut found: Vec<Entry> = Vec::new();
    // Where the comments above the next entry start, after the last one's.
    let mut gap = None;
    for (start, line) in body {
        let start = start + block.body;
        if is_blank_or_comment(line) {
            gap.get_or_insert(start);
            continue;
        }
        let at = indent(line);
        let item = *item.get_or_insert(at);
        let rest = &line[at..];
        let starts = at == item
            && match kind {
                Kind::Sequence => rest.starts_with("- ") || rest.trim_end() == "-",
                Kind::Mapping => !rest.starts_with('-'),
            };
        if starts {
            found.push(Entry {
                span: gap.take().unwrap_or(start)..start + line.len(),
                head: start,
            });
        } else if at < item || (at == item && kind == Kind::Sequence) || found.is_empty() {
            // Not a list, or a map, of lines as this reads them.
            return None;
        } else {
            gap = None;
            found.last_mut()?.span.end = start + line.len();
        }
    }
    Some(found)
}

/// The indent the part's entries are written at, or two spaces.
fn item_indent(text: &str, entries: &[Entry]) -> usize {
    entries.first().map_or(2, |e| indent(&text[e.head..]))
}

/// `entry`, written at column 0, put at the part's indent.
fn indented(entry: &str, by: usize) -> String {
    let pad = " ".repeat(by);
    let mut out = String::new();
    for line in entry.split_inclusive('\n') {
        if line.trim().is_empty() {
            out.push_str(line);
        } else {
            out.push_str(&pad);
            out.push_str(line);
        }
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// `entry` put at place `at` among the part's entries, or `None` when the
/// part is not written a line an entry. An entry given as written (an
/// inverse's `text`) goes as it is; one written anew, at the part's indent.
fn insert_entry(text: &str, key: &str, kind: Kind, at: usize, entry: &str) -> Option<String> {
    let found = entries(text, key, kind)?;
    if found.is_empty() {
        return None;
    }
    let entry = fit(text, &found, entry);
    let place = match found.get(at) {
        Some(e) => e.span.start,
        None => found.last()?.span.end,
    };
    Some(format!("{}{}{}", &text[..place], entry, &text[place..]))
}

/// The part's entry at place `at` taken out, and its text as written, or
/// `None` when the part is not written a line an entry. The last entry
/// taken out leaves the part written empty, inline.
fn remove_entry(text: &str, key: &str, kind: Kind, at: usize) -> Option<(String, String)> {
    let found = entries(text, key, kind)?;
    let e = found.get(at)?;
    let taken = text[e.span.clone()].to_string();
    if found.len() == 1 {
        let block = blocks(text).into_iter().find(|b| b.key == key)?;
        let empty = match kind {
            Kind::Sequence => "[]",
            Kind::Mapping => "{}",
        };
        let head = &text[block.span.start..block.body];
        let name = &head[..head.find(':')?];
        let rest = format!(
            "{}{}: {}\n{}",
            &text[..block.span.start],
            name,
            empty,
            &text[block.span.end..]
        );
        return Some((rest, taken));
    }
    Some((
        format!("{}{}", &text[..e.span.start], &text[e.span.end..]),
        taken,
    ))
}

/// The part's entry at place `at` made `entry`, and its text as it was.
fn replace_entry(
    text: &str,
    key: &str,
    kind: Kind,
    at: usize,
    entry: &str,
) -> Option<(String, String)> {
    let found = entries(text, key, kind)?;
    let e = found.get(at)?;
    let taken = text[e.span.clone()].to_string();
    // The comments written above it stay with it, unless the entry given
    // is the whole of it, as written.
    let keep = if is_written(entry) {
        e.span.start
    } else {
        e.head
    };
    let entry = fit(text, &found, entry);
    Some((
        format!("{}{}{}", &text[..keep], entry, &text[e.span.end..]),
        taken,
    ))
}

/// Whether `entry` is an entry as the file had it (an inverse's `text`),
/// already at the part's indent, and not one written anew at column 0.
fn is_written(entry: &str) -> bool {
    entry
        .lines()
        .find(|l| !l.trim().is_empty())
        .is_some_and(|l| l.starts_with([' ', '#']) || l.trim_start().starts_with('#'))
}

/// `entry` as it goes among `found`: as written, or written anew at their
/// indent.
fn fit(text: &str, found: &[Entry], entry: &str) -> String {
    if is_written(entry) {
        entry.to_string()
    } else {
        indented(entry, item_indent(text, found))
    }
}

/// Where among the palette's overrides `slot` is: `Some(None)` when it is
/// not one of them, and `None` when the palette is not written a line an
/// override.
fn palette_place(text: &str, slot: &str) -> Option<Option<usize>> {
    let found = entries(text, "palette", Kind::Mapping)?;
    let at = found.iter().position(|e| {
        let line = text[e.head..].lines().next().unwrap_or_default();
        top_key(line.trim_start()).as_deref() == Some(slot)
    });
    Some(at)
}

/// The part `key` of the file made `block` (taken out, when empty): in its
/// place, or, when the file has no such part, last.
fn put_block(text: &str, key: &str, block: &str) -> String {
    let found = blocks(text);
    let mut block = block.to_string();
    if !block.is_empty() && !block.ends_with('\n') {
        block.push('\n');
    }
    if let Some(b) = found.iter().find(|b| b.key == key) {
        return format!("{}{}{}", &text[..b.span.start], block, &text[b.span.end..]);
    }
    if block.is_empty() {
        return text.to_string();
    }
    let gap = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    format!("{text}{gap}{block}")
}

/// The order a section's, a tempo map's and a tempo change's fields are
/// written in: as their types declare them, and as people write them, name
/// and bounds first. A field not here goes after these.
const ORDER: &[&str] = &[
    "name",
    "start_measure",
    "end_measure",
    "start_beat",
    "end_beat",
    "color",
    "measure",
    "beat",
    "bpm",
    "time_signature",
    "start",
    "changes",
    "transition",
];

/// `value` as YAML, its maps' keys in [`ORDER`].
fn ordered(value: &serde_json::Value) -> Yaml {
    match value {
        serde_json::Value::Null => Yaml::Null,
        serde_json::Value::Bool(b) => Yaml::Boolean(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => Yaml::Integer(i),
            None => Yaml::Real(n.to_string()),
        },
        serde_json::Value::String(s) => Yaml::String(s.clone()),
        serde_json::Value::Array(items) => Yaml::Array(items.iter().map(ordered).collect()),
        serde_json::Value::Object(fields) => {
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_by_key(|(k, _)| ORDER.iter().position(|o| o == k).unwrap_or(ORDER.len()));
            Yaml::Hash(
                fields
                    .into_iter()
                    .map(|(k, v)| (Yaml::String(k.clone()), ordered(v)))
                    .collect(),
            )
        }
    }
}

/// `value` written as mtrack writes YAML, at column 0.
fn yaml(value: &impl Serialize, key: &'static str) -> Result<String, OpError> {
    let unwritable = |e: String| OpError::Unwritable(key, e);
    let value = serde_json::to_value(value).map_err(|e| unwritable(e.to_string()))?;
    let mut text = String::new();
    YamlEmitter::new(&mut text)
        .dump(&ordered(&value))
        .map_err(|e| unwritable(e.to_string()))?;
    let text = text.strip_prefix("---\n").unwrap_or(&text);
    Ok(format!("{}\n", text.trim_end_matches('\n')))
}

/// An entry of the part `key` written anew, at column 0: a section as
/// `- name: …`, an override as `slot: colour`.
fn entry_text(value: &impl Serialize, key: &'static str) -> Result<String, OpError> {
    let written = yaml(value, key)?;
    if key != "sections" {
        return Ok(written);
    }
    let mut out = String::new();
    for (i, line) in written.lines().enumerate() {
        out.push_str(if i == 0 { "- " } else { "  " });
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}

/// The part `key` written anew as `value`, its key and all.
fn block_text(key: &'static str, value: &impl Serialize) -> Result<String, OpError> {
    yaml(&BTreeMap::from([(key, value)]), key)
}

fn rewrite_sections(text: &str, sections: &[Section]) -> Result<String, OpError> {
    let block = if sections.is_empty() {
        "sections: []\n".to_string()
    } else {
        let mut block = "sections:\n".to_string();
        for section in sections {
            block.push_str(&indented(&entry_text(section, "sections")?, 2));
        }
        block
    };
    Ok(put_block(text, "sections", &block))
}

fn rewrite_palette(text: &str, palette: &BTreeMap<String, String>) -> Result<String, OpError> {
    let block = if palette.is_empty() {
        String::new()
    } else {
        block_text("palette", palette)?
    };
    Ok(put_block(text, "palette", &block))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TempoChangeConfig;

    const SONG: &str = "\
# The opener.
name: Battle Scarred
tracks:
  - name: click
    file: click.wav # the click
sections:
  # Before the band comes in.
  - name: intro
    start_measure: 1
    end_measure: 5

  # The first verse.
  - name: verse
    start_measure: 5
    end_measure: 13
    color: \"#5ecaea\"
  - name: chorus
    start_measure: 13
    end_measure: 21
  # Trailing remark.

# The light shows.
lighting:
  - file: lighting/show.light
palette:
  front: \"#ff2000\" # hot
  back: blue
";

    fn section(name: &str, start: usize, end: usize) -> Section {
        Section {
            name: name.to_string(),
            start_measure: start,
            end_measure: end,
            start_beat: None,
            end_beat: None,
            color: None,
        }
    }

    fn tempo() -> TempoConfig {
        TempoConfig {
            bpm: 132.0,
            time_signature: "4/4".to_string(),
            start: Some(0.5),
            changes: vec![TempoChangeConfig {
                measure: 17,
                beat: None,
                bpm: Some(140.0),
                time_signature: None,
                transition: None,
            }],
        }
    }

    /// `op` applied to `text`, its result read, and its inverse giving
    /// back `text`; answers the result.
    fn round_trip(text: &str, op: SongOp) -> String {
        round_trip_by(text, op).0
    }

    /// As [`round_trip`], answering the inverse too.
    fn round_trip_by(text: &str, op: SongOp) -> (String, SongOp) {
        let mut edited = text.to_string();
        let applied = apply(&mut edited, &op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
        checked(&edited).unwrap_or_else(|e| panic!("{op:?} gave {edited}: {e:?}"));
        let mut back = edited.clone();
        apply(&mut back, &applied.inverse).unwrap_or_else(|e| panic!("{:?}: {e}", applied.inverse));
        assert_eq!(back, text, "{op:?}, taken back by {:?}", applied.inverse);
        (edited, applied.inverse)
    }

    /// As [`round_trip`], its inverse putting back only what `op` changed,
    /// so that what others changed since stays.
    fn local(text: &str, op: SongOp) -> String {
        let (edited, inverse) = round_trip_by(text, op);
        assert!(!whole(&inverse), "{inverse:?}");
        edited
    }

    /// Whether `inverse` puts back the whole of its part of the file, and
    /// not only what its operation changed.
    fn whole(inverse: &SongOp) -> bool {
        inverse.was().is_some()
    }

    fn sections(text: &str) -> Vec<String> {
        read(text)
            .unwrap()
            .sections()
            .iter()
            .map(|s| s.name.clone())
            .collect()
    }

    /// Every song's `song.yaml` in the repository's examples, and this
    /// file's own.
    fn examples() -> Vec<String> {
        let mut found: Vec<_> = std::fs::read_dir("../../examples/songs")
            .unwrap()
            .flatten()
            .map(|e| e.path().join("song.yaml"))
            .filter(|p| p.exists())
            .collect();
        found.sort();
        assert!(!found.is_empty(), "the examples have songs");
        let mut texts: Vec<String> = found
            .iter()
            .map(|p| std::fs::read_to_string(p).unwrap())
            .collect();
        texts.push(SONG.to_string());
        texts.push(COMPACT.to_string());
        texts
    }

    /// A list written with its items at the start of the line, and a file
    /// whose last line has no line break.
    const COMPACT: &str = "name: x\nsections:\n- name: a\n  start_measure: 1\n  end_measure: 3\n# b\n- name: b\n  start_measure: 3\n  end_measure: 5\ntracks: []\npalette:\n  one: red";

    #[test]
    fn a_list_written_at_the_start_of_the_line_is_edited_in_place() {
        let edited = local(
            COMPACT,
            SongOp::InsertSection {
                at: 1,
                section: section("new", 2, 3),
                text: None,
                was: None,
            },
        );
        assert!(edited.contains(
            "  end_measure: 3\n- name: new\n  start_measure: 2\n  end_measure: 3\n# b\n- name: b"
        ));
        let edited = local(
            COMPACT,
            SongOp::RemoveSection {
                section: 1,
                was: None,
            },
        );
        assert!(edited.contains("  end_measure: 3\ntracks: []"));
        assert!(edited.ends_with("one: red"));
    }

    #[test]
    fn every_operation_on_every_example_song_is_taken_back() {
        for text in examples() {
            let song = read(&text).unwrap();
            let count = song.sections().len();
            for at in 0..=count {
                round_trip(
                    &text,
                    SongOp::InsertSection {
                        at,
                        section: section("new", 1, 2),
                        text: None,
                        was: None,
                    },
                );
            }
            for at in 0..count {
                round_trip(
                    &text,
                    SongOp::RemoveSection {
                        section: at,
                        was: None,
                    },
                );
                round_trip(
                    &text,
                    SongOp::ReplaceSection {
                        section: at,
                        with: section("changed", 2, 3),
                        text: None,
                        was: None,
                    },
                );
            }
            for tempo in [Some(tempo()), None] {
                round_trip(
                    &text,
                    SongOp::SetTempo {
                        tempo,
                        text: None,
                        before: None,
                    },
                );
            }
            let slots = song.palette().keys().cloned().chain(["new".to_string()]);
            for slot in slots.collect::<Vec<_>>() {
                for color in [Some("#123456".to_string()), None] {
                    round_trip(
                        &text,
                        SongOp::SetPaletteColor {
                            slot: slot.clone(),
                            at: None,
                            color,
                            text: None,
                            was: None,
                        },
                    );
                }
            }
        }
    }

    #[test]
    fn the_catalogue_names_each_operation() {
        let ops = [
            SongOp::RemoveSection {
                section: 0,
                was: None,
            },
            SongOp::SetTempo {
                tempo: None,
                text: None,
                before: None,
            },
        ];
        for op in ops {
            assert!(OPERATIONS.iter().any(|o| o.name == op.name()));
        }
        assert!(OPERATIONS.iter().all(|o| o.area == "song"));
    }

    #[test]
    fn a_section_is_put_in_and_taken_back_among_the_others() {
        for at in 0..=3 {
            let edited = local(
                SONG,
                SongOp::InsertSection {
                    at,
                    section: section("bridge", 21, 25),
                    text: None,
                    was: None,
                },
            );
            assert_eq!(sections(&edited)[at], "bridge");
            assert_eq!(sections(&edited).len(), 4);
            // Only the sections changed: the rest is as written.
            assert!(edited.contains("file: click.wav # the click"));
            assert!(edited.contains("  # The first verse.\n  - name: verse"));
            assert!(edited.ends_with("palette:\n  front: \"#ff2000\" # hot\n  back: blue\n"));
        }
    }

    #[test]
    fn a_section_taken_out_goes_with_its_comments_and_comes_back_with_them() {
        for at in 0..3 {
            let (edited, inverse) = round_trip_by(
                SONG,
                SongOp::RemoveSection {
                    section: at,
                    was: None,
                },
            );
            assert_eq!(sections(&edited).len(), 2);
            // Put back by itself, so that what others changed since stays.
            assert!(!whole(&inverse), "{inverse:?}");
        }
        let edited = round_trip(
            SONG,
            SongOp::RemoveSection {
                section: 0,
                was: None,
            },
        );
        assert!(!edited.contains("Before the band"));
        assert!(edited.contains("sections:\n\n  # The first verse.\n  - name: verse"));
        let edited = round_trip(
            SONG,
            SongOp::RemoveSection {
                section: 1,
                was: None,
            },
        );
        assert!(!edited.contains("The first verse"));
        assert!(edited.contains("# Before the band comes in."));
    }

    #[test]
    fn a_section_is_changed_in_place_and_changed_back() {
        let mut moved = section("verse", 6, 14);
        moved.start_beat = Some(2.5);
        moved.color = Some("#ff8800".to_string());
        let edited = local(
            SONG,
            SongOp::ReplaceSection {
                section: 1,
                with: moved.clone(),
                text: None,
                was: None,
            },
        );
        assert_eq!(read(&edited).unwrap().sections()[1], moved);
        // Its comment stays above it.
        assert!(edited.contains("  # The first verse.\n  - name: verse\n    start_measure: 6"));
    }

    #[test]
    fn every_section_taken_out_one_by_one_and_put_back() {
        let mut text = SONG.to_string();
        let mut inverses = Vec::new();
        while !read(&text).unwrap().sections().is_empty() {
            let applied = apply(
                &mut text,
                &SongOp::RemoveSection {
                    section: 0,
                    was: None,
                },
            )
            .unwrap();
            inverses.push(applied.inverse);
        }
        assert!(text.contains("sections: []\n"));
        checked(&text).unwrap();
        for inverse in inverses.into_iter().rev() {
            apply(&mut text, &inverse).unwrap();
        }
        assert_eq!(text, SONG);
    }

    #[test]
    fn sections_written_inline_or_not_at_all_are_written_anew_and_given_back() {
        let bare = "name: x\ntracks: []\n";
        let edited = round_trip(
            bare,
            SongOp::InsertSection {
                at: 0,
                section: section("intro", 1, 5),
                text: None,
                was: None,
            },
        );
        assert_eq!(sections(&edited), ["intro"]);
        let inline =
            "name: x\nsections: [{name: a, start_measure: 1, end_measure: 2}]\ntracks: []\n";
        let edited = round_trip(
            inline,
            SongOp::InsertSection {
                at: 1,
                section: section("b", 2, 3),
                text: None,
                was: None,
            },
        );
        assert_eq!(sections(&edited), ["a", "b"]);
        // In its place among the file's parts.
        assert!(edited.starts_with("name: x\nsections:\n  - name: a\n"));
        assert!(edited.ends_with("tracks: []\n"));
        round_trip(
            inline,
            SongOp::RemoveSection {
                section: 0,
                was: None,
            },
        );
    }

    #[test]
    fn a_section_out_of_place_is_refused_and_the_text_kept() {
        let mut text = SONG.to_string();
        assert_eq!(
            apply(
                &mut text,
                &SongOp::RemoveSection {
                    section: 3,
                    was: None
                }
            ),
            Err(OpError::NoSection(3))
        );
        assert_eq!(
            apply(
                &mut text,
                &SongOp::InsertSection {
                    at: 4,
                    section: section("x", 1, 2),
                    text: None,
                    was: None
                }
            ),
            Err(OpError::SectionOutOfRange(4))
        );
        assert_eq!(text, SONG);
    }

    #[test]
    fn the_tempo_map_is_put_in_changed_and_taken_out() {
        let edited = round_trip(
            SONG,
            SongOp::SetTempo {
                tempo: Some(tempo()),
                text: None,
                before: None,
            },
        );
        assert_eq!(read(&edited).unwrap().tempo(), Some(&tempo()));
        assert!(edited.starts_with(&SONG[..SONG.len() - 1]));
        let mut slower = tempo();
        slower.bpm = 90.0;
        slower.changes.clear();
        let changed = round_trip(
            &edited,
            SongOp::SetTempo {
                tempo: Some(slower.clone()),
                text: None,
                before: None,
            },
        );
        assert_eq!(read(&changed).unwrap().tempo(), Some(&slower));
        assert_eq!(
            read(&round_trip(
                &edited,
                SongOp::SetTempo {
                    tempo: None,
                    text: None,
                    before: None
                }
            ))
            .unwrap()
            .tempo(),
            None
        );
    }

    #[test]
    fn a_tempo_map_taken_out_comes_back_where_it_was_as_it_was() {
        let text = "\
name: x
# The click is wrong here.
tempo:
  bpm: 120 # by ear
  time_signature: 4/4
tracks: []
";
        let edited = round_trip(
            text,
            SongOp::SetTempo {
                tempo: None,
                text: None,
                before: None,
            },
        );
        assert_eq!(edited, "name: x\ntracks: []\n");
        // Between comments: above it its own, below it the next part's.
        let text = "\
name: x

# By ear.
tempo:
  bpm: 120

# The tracks.
tracks: []
";
        let edited = round_trip(
            text,
            SongOp::SetTempo {
                tempo: None,
                text: None,
                before: None,
            },
        );
        assert_eq!(edited, "name: x\n\n# The tracks.\ntracks: []\n");
        // With comments after it, the file's last.
        round_trip(
            "name: x\ntracks: []\ntempo:\n  bpm: 120\n\n# The end.\n",
            SongOp::SetTempo {
                tempo: None,
                text: None,
                before: None,
            },
        );
        // And as the last part of the file.
        round_trip(
            "name: x\ntracks: []\n# By ear.\ntempo:\n  bpm: 120\n",
            SongOp::SetTempo {
                tempo: None,
                text: None,
                before: None,
            },
        );
    }

    #[test]
    fn a_palette_override_is_set_changed_and_taken_out_in_place() {
        let edited = local(
            SONG,
            SongOp::SetPaletteColor {
                slot: "accent".to_string(),
                at: None,
                color: Some("#2040ff".to_string()),
                text: None,
                was: None,
            },
        );
        assert_eq!(read(&edited).unwrap().palette()["accent"], "#2040ff");
        assert!(edited.contains("  back: blue\n  accent:"));
        let edited = local(
            SONG,
            SongOp::SetPaletteColor {
                slot: "front".to_string(),
                at: None,
                color: Some("red".to_string()),
                text: None,
                was: None,
            },
        );
        assert!(edited.contains("palette:\n  front: red\n  back: blue\n"));
        let edited = local(
            SONG,
            SongOp::SetPaletteColor {
                slot: "front".to_string(),
                at: None,
                color: None,
                text: None,
                was: None,
            },
        );
        assert!(edited.ends_with("palette:\n  back: blue\n"));
        // Taking out one that is not there changes nothing.
        let same = local(
            SONG,
            SongOp::SetPaletteColor {
                slot: "nowhere".to_string(),
                at: None,
                color: None,
                text: None,
                was: None,
            },
        );
        assert_eq!(same, SONG);
    }

    #[test]
    fn a_palette_is_made_and_emptied() {
        let bare = "name: x\ntracks: []\n";
        let edited = round_trip(
            bare,
            SongOp::SetPaletteColor {
                slot: "front".to_string(),
                at: None,
                color: Some("#2040ff".to_string()),
                text: None,
                was: None,
            },
        );
        assert_eq!(read(&edited).unwrap().palette()["front"], "#2040ff");
        let mut text = edited;
        apply(
            &mut text,
            &SongOp::SetPaletteColor {
                slot: "front".to_string(),
                at: None,
                color: None,
                text: None,
                was: None,
            },
        )
        .unwrap();
        assert!(read(&text).unwrap().palette().is_empty());
        checked(&text).unwrap();
    }

    #[test]
    fn a_bad_colour_is_applied_but_not_checked() {
        let mut text = SONG.to_string();
        apply(
            &mut text,
            &SongOp::SetPaletteColor {
                slot: "front".to_string(),
                at: None,
                color: Some("not a colour".to_string()),
                text: None,
                was: None,
            },
        )
        .unwrap();
        assert!(checked(&text).is_err());
    }

    #[test]
    fn an_operation_reads_and_writes_as_json() {
        let op: SongOp = serde_json::from_value(serde_json::json!({
            "op": "set_palette_color", "slot": "front", "color": "red"
        }))
        .unwrap();
        assert_eq!(op.name(), "song.set_palette_color");
        let back = serde_json::to_value(&op).unwrap();
        assert_eq!(
            back,
            serde_json::json!({"op": "set_palette_color", "slot": "front", "color": "red"})
        );
    }
}
