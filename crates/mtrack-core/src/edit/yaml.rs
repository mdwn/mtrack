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
//! A YAML config file's text, edited a part at a time: what the song's and
//! a playlist's operations share. A file's parts are the keys written at
//! the start of a line; a part written a line an entry (`- …` or `key: …`)
//! has its entries found by their indent, each with the comments written
//! above it, so one is put in, changed or taken out and the rest of the
//! file, comments and all, is left as it was written. What is written anew
//! is written as mtrack writes YAML ([`crate::util::to_yaml_string`]).

use std::ops::Range;

use serde::Serialize;

/// A part of a song's file: a key written at the start of a line, and what
/// is written under it.
pub(super) struct Block {
    pub(super) key: String,
    /// From the start of its key's line to the end of the last line that
    /// is its, as bytes of the text. Comments and blank lines after it, at
    /// the start of the line, are the next part's.
    pub(super) span: Range<usize>,
    /// Its first line's end: where what is under it starts.
    pub(super) body: usize,
}

/// The text's lines, each with where it starts and its line ending.
pub(super) fn lines(text: &str) -> Vec<(usize, &str)> {
    let mut at = 0;
    text.split_inclusive('\n')
        .map(|line| {
            let start = at;
            at += line.len();
            (start, line)
        })
        .collect()
}

pub(super) fn is_blank_or_comment(line: &str) -> bool {
    let t = line.trim_start();
    t.is_empty() || t.starts_with('#')
}

pub(super) fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// The key a line starts a part of the file with, when it does.
pub(super) fn top_key(line: &str) -> Option<String> {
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
pub(super) fn comments_above(text: &str, at: usize) -> usize {
    let mut start = at;
    for (line_start, line) in lines(&text[..at]).into_iter().rev() {
        // At the margin only: an indented comment is the last line of the
        // part above, as `blocks` reads it, not this part's.
        if indent(line) > 0 || !line.starts_with('#') {
            break;
        }
        start = line_start;
    }
    start
}

/// Where the blank lines after `at` end.
pub(super) fn blanks_after(text: &str, at: usize) -> usize {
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
pub(super) fn blocks(text: &str) -> Vec<Block> {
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
pub(super) enum Kind {
    Sequence,
    Mapping,
}

/// An entry of a part: from the comments written above it to the end of its
/// last line, and where its own first line is.
pub(super) struct Entry {
    span: Range<usize>,
    pub(super) head: usize,
}

/// The entries of the part `key` of the file, each written on lines of its
/// own under it; `None` when the part is not there or is written otherwise
/// (inline, `key: [...]`), which an edit then writes anew.
pub(super) fn entries(text: &str, key: &str, kind: Kind) -> Option<Vec<Entry>> {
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
pub(super) fn item_indent(text: &str, entries: &[Entry]) -> usize {
    entries.first().map_or(2, |e| indent(&text[e.head..]))
}

/// `entry`, written at column 0, put at the part's indent.
pub(super) fn indented(entry: &str, by: usize) -> String {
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
pub(super) fn insert_entry(
    text: &str,
    key: &str,
    kind: Kind,
    at: usize,
    entry: &str,
) -> Option<String> {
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
pub(super) fn remove_entry(
    text: &str,
    key: &str,
    kind: Kind,
    at: usize,
) -> Option<(String, String)> {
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
pub(super) fn replace_entry(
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
pub(super) fn is_written(entry: &str) -> bool {
    entry
        .lines()
        .find(|l| !l.trim().is_empty())
        .is_some_and(|l| l.starts_with([' ', '#']) || l.trim_start().starts_with('#'))
}

/// `entry` as it goes among `found`: as written, or written anew at their
/// indent.
pub(super) fn fit(text: &str, found: &[Entry], entry: &str) -> String {
    if is_written(entry) {
        entry.to_string()
    } else {
        indented(entry, item_indent(text, found))
    }
}

/// The list `key` written anew as `items`, an entry a `- `, in its place:
/// what a list part falls back to when an entry cannot be put in, changed
/// or taken out where it is written.
pub(super) fn rewritten_list<T: Serialize>(
    text: &str,
    key: &str,
    items: &[T],
) -> Result<String, String> {
    let block = if items.is_empty() {
        format!("{key}: []\n")
    } else {
        let mut block = format!("{key}:\n");
        for item in items {
            block.push_str(&indented(&item_text(item)?, 2));
        }
        block
    };
    Ok(put_block(text, key, &block))
}

/// The part `key` of the file made `block` (taken out, when empty): in its
/// place, or, when the file has no such part, last.
pub(super) fn put_block(text: &str, key: &str, block: &str) -> String {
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

/// `value` written as mtrack writes YAML, at column 0.
pub(super) fn yaml(value: &impl Serialize) -> Result<String, String> {
    let text = crate::util::to_yaml_string(value).map_err(|e| e.to_string())?;
    let text = text.strip_prefix("---\n").unwrap_or(&text);
    Ok(format!("{}\n", text.trim_end_matches('\n')))
}

/// `value` written as an item of a list, at column 0: `- name: …` for a
/// map, `- name` for a string.
pub(super) fn item_text(value: &impl Serialize) -> Result<String, String> {
    let written = yaml(value)?;
    let mut out = String::new();
    for (i, line) in written.lines().enumerate() {
        out.push_str(if i == 0 { "- " } else { "  " });
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}

/// The part `key` of `text` as written: from its key's line to the end of
/// its last line, the comments above it not with it. What an inverse's
/// `text` carries and [`set_part`] takes; a file whose last line has no line
/// break reads as though it had one, as [`set_whole`] edits it. `None` when
/// the file does not write it.
pub(super) fn part_text(text: &str, key: &str) -> Option<String> {
    let ended;
    let text = if !text.is_empty() && !text.ends_with('\n') {
        ended = format!("{text}\n");
        &ended
    } else {
        text
    };
    blocks(text)
        .into_iter()
        .find(|block| block.key == key)
        .map(|block| text[block.span].to_string())
}

/// The part `key` of `text` made `block`, written whole, or taken out
/// (`None`): what a part a file has at most one of (a song's `tempo:`, a
/// playlist's `ambient:`) is set by. Taken out, it goes with the comments
/// written just above it and the blank lines after it, which come back
/// with it. Put where there was none, it goes `gap` lines above the part
/// `before` names (just above its comments, without a `gap`), or, with no
/// such part, `gap` lines below the file's last part (just after it).
/// Answers the part's text as it was (with those comments and lines, when it
/// is taken out) and, when it is taken out, the part after it and the gap:
/// what puts it back where it was.
pub(super) fn set_part(
    edited: &mut String,
    key: &str,
    block: Option<String>,
    before: Option<&str>,
    gap: Option<usize>,
) -> (Option<String>, Option<String>, Option<usize>) {
    let found = blocks(edited);
    let at = found.iter().position(|b| b.key == key);
    match (block, at) {
        (None, Some(i)) => {
            let start = comments_above(edited, found[i].span.start);
            let end = blanks_after(edited, found[i].span.end);
            let old = edited[start..end].to_string();
            // Where it was: so many lines above the part after it, or below
            // the part before it when it was the last.
            let (next, lines) = match found.get(i + 1) {
                Some(next) => (
                    Some(next.key.clone()),
                    lines_between(edited, end, next.span.start),
                ),
                None => {
                    let above = i.checked_sub(1).map_or(0, |p| found[p].span.end);
                    (None, lines_between(edited, above, start))
                }
            };
            edited.replace_range(start..end, "");
            (Some(old), next, Some(lines))
        }
        (None, None) => (None, None, None),
        (Some(mut block), Some(i)) => {
            let span = found[i].span.clone();
            let old = edited[span.clone()].to_string();
            if !block.ends_with('\n') {
                block.push('\n');
            }
            edited.replace_range(span, &block);
            (Some(old), None, None)
        }
        (Some(block), None) => {
            let place = match before.and_then(|name| found.iter().find(|b| b.key == name)) {
                Some(b) => match gap {
                    Some(gap) => lines_back(edited, b.span.start, gap),
                    None => comments_above(edited, b.span.start),
                },
                None => {
                    let last = found.last().map_or(0, |b| b.span.end);
                    lines_on(edited, last, gap.unwrap_or(0))
                }
            };
            edited.insert_str(place, &block);
            (None, None, None)
        }
    }
}

/// The part `key` of `text`, a map written a key a line, as it is with the
/// keys that differ between `was` and `want` (its value as the file reads,
/// and as it is meant; JSON) changed, one by one, each the same way: so the
/// keys it keeps, the comments among them and the keys its type does not
/// know, which neither value has, stay as written. Its key and all. A list
/// of maps is brought entry by entry ([`list_brought`]), and a plain value
/// keeps the comment on its line ([`commented`]). `None` when the part is
/// not written so, or the two values are not alike: it is then written
/// anew.
pub(super) fn part_brought(
    text: &str,
    key: &str,
    was: &serde_json::Value,
    want: &serde_json::Value,
) -> Option<String> {
    use serde_json::Value::{Array, Object};
    match (was, want) {
        (Array(was), Array(want)) => list_brought(text, key, was, want),
        (Object(was), Object(want)) => within(text, key, |inner| brought(inner, was, want)),
        // A value on its key's line keeps the comment beside it.
        (Array(_) | Object(_), _) | (_, Array(_) | Object(_)) => None,
        (_, want) => written_part(key, want).map(|written| commented(text, key, written)),
    }
}

/// The part `key` of `text`, a list of maps written an entry a `- `, with
/// each entry that differs brought as a map is ([`brought`]): only what
/// changed in it changes, its comments and the keys it leaves unwritten
/// staying as they are. `None` (for the caller to write the part anew)
/// unless both lists have the same entries, each a map written so.
fn list_brought(
    text: &str,
    key: &str,
    was: &[serde_json::Value],
    want: &[serde_json::Value],
) -> Option<String> {
    if was.len() != want.len() {
        return None;
    }
    let block = blocks(text).into_iter().find(|b| b.key == key)?;
    let head = &text[block.span.start..block.body];
    let after = head[head.find(':')? + 1..].trim();
    if !(after.is_empty() || after.starts_with('#')) {
        return None;
    }
    let body = &text[block.body..block.span.end];
    let by = lines(body)
        .into_iter()
        .filter(|(_, line)| !is_blank_or_comment(line))
        .map(|(_, line)| indent(line))
        .min()?;
    let starts_entry = |line: &str| {
        !is_blank_or_comment(line) && indent(line) == by && line[by..].starts_with("- ")
    };
    // What comes before the first entry, then each entry's lines.
    let mut before = String::new();
    let mut entries: Vec<Vec<&str>> = Vec::new();
    for (_, line) in lines(body) {
        if starts_entry(line) {
            entries.push(vec![line]);
        } else if let Some(entry) = entries.last_mut() {
            if !is_blank_or_comment(line) && indent(line) < by + 2 {
                return None;
            }
            entry.push(line);
        } else if is_blank_or_comment(line) {
            before.push_str(line);
        } else {
            return None;
        }
    }
    if entries.len() != was.len() {
        return None;
    }
    let mut out = before;
    for (entry, (was, want)) in entries.iter().zip(was.iter().zip(want)) {
        if was == want {
            entry.iter().for_each(|line| out.push_str(line));
            continue;
        }
        // The entry as a map at column 0, brought, and put back.
        let mut map = entry[0][by + 2..].to_string();
        for line in &entry[1..] {
            map.push_str(&line[indent(line).min(by + 2)..]);
        }
        let map = brought(&map, was.as_object()?, want.as_object()?)?;
        // Its first line goes after the `- `: a comment or a blank there
        // would make the entry nothing.
        if lines(&map)
            .first()
            .is_none_or(|(_, line)| is_blank_or_comment(line))
        {
            return None;
        }
        for (i, (_, line)) in lines(&map).into_iter().enumerate() {
            if i == 0 {
                out.push_str(&" ".repeat(by));
                out.push_str("- ");
            } else if !line.trim().is_empty() {
                out.push_str(&" ".repeat(by + 2));
            }
            out.push_str(line);
        }
    }
    let head = if head.ends_with('\n') {
        head.to_string()
    } else {
        format!("{head}\n")
    };
    Some(format!("{head}{out}"))
}

/// The part `key` of `text`, a map written a key a line, with what is under
/// it made `edit`'s answer to it (taken to column 0, and put back at its
/// indent). Its key and all. `None` when it is not written so, when `edit`
/// answers none, or when it leaves the part nothing under it.
fn within(text: &str, key: &str, edit: impl FnOnce(&str) -> Option<String>) -> Option<String> {
    let block = blocks(text).into_iter().find(|b| b.key == key)?;
    let head = &text[block.span.start..block.body];
    let after = head[head.find(':')? + 1..].trim();
    if !(after.is_empty() || after.starts_with('#')) {
        return None;
    }
    let body = &text[block.body..block.span.end];
    let by = lines(body)
        .into_iter()
        .filter(|(_, line)| !is_blank_or_comment(line))
        .map(|(_, line)| indent(line))
        .min()?;
    if by == 0 {
        return None;
    }
    let mut inner = String::new();
    for (_, line) in lines(body) {
        if !is_blank_or_comment(line) && line[by..].starts_with('-') {
            // A list, not a map.
            return None;
        }
        inner.push_str(&line[indent(line).min(by)..]);
    }
    let inner = edit(&inner)?;
    if lines(&inner)
        .iter()
        .all(|(_, line)| is_blank_or_comment(line))
    {
        return None;
    }
    let head = if head.ends_with('\n') {
        head.to_string()
    } else {
        format!("{head}\n")
    };
    Some(format!("{head}{}", indented(&inner, by)))
}

/// `text` without the key at `path` (`["dmx", "lighting", "fixtures"]`),
/// each but the last a map written a key a line, with the comments just
/// above it: the rest as written. `None` when it is not there so.
pub(super) fn without(text: &str, path: &[&str]) -> Option<String> {
    let (first, rest) = path.split_first()?;
    let mut edited = text.to_string();
    if rest.is_empty() {
        blocks(text).iter().find(|b| b.key == *first)?;
        set_part(&mut edited, first, None, None, None);
    } else {
        let part = within(text, first, |inner| without(inner, rest))?;
        set_part(&mut edited, first, Some(part), None, None);
    }
    Some(edited)
}

/// `text`, a map written a key a line at column 0, with each key that
/// differs between `was` and `want` set to `want`'s value, as
/// [`part_brought`] sets a part's: a null, or none, takes the key out; a
/// key neither has is left as written.
pub(super) fn brought(
    text: &str,
    was: &serde_json::Map<String, serde_json::Value>,
    want: &serde_json::Map<String, serde_json::Value>,
) -> Option<String> {
    let mut text = text.to_string();
    let mut keys: Vec<&String> = was.keys().chain(want.keys()).collect();
    keys.sort();
    keys.dedup();
    for key in keys {
        let (old, new) = (
            was.get(key).filter(|v| !v.is_null()),
            want.get(key).filter(|v| !v.is_null()),
        );
        if old == new {
            continue;
        }
        let block = match (old, new) {
            (_, None) => None,
            (Some(old), Some(new)) => Some(
                part_brought(&text, key, old, new)
                    .or_else(|| flow_part(&text, key, new))
                    .or_else(|| written_part(key, new))?,
            ),
            (None, Some(new)) => {
                Some(flow_part(&text, key, new).or_else(|| written_part(key, new))?)
            }
        };
        set_part(&mut text, key, block, None, None);
    }
    Some(text)
}

/// `key: [a, b]`, a list of plain values written on its key's line, when
/// the map `text` writes such a list so: the key's own line, or, for a key
/// it does not have yet, any of its keys' (`track_mappings` written
/// `keys: [5, 6]`). The comment beside the key stays. `None` for any other
/// value, or a map that writes its lists a `- ` a line.
fn flow_part(text: &str, key: &str, value: &serde_json::Value) -> Option<String> {
    let items = value.as_array()?;
    if items.is_empty() || items.iter().any(|v| v.is_array() || v.is_object()) {
        return None;
    }
    let flow = |part: &str| {
        part.split_once(':')
            .is_some_and(|(_, rest)| rest.trim_start().starts_with('['))
    };
    let found = blocks(text);
    let written_so = match found.iter().find(|b| b.key == key) {
        Some(b) => flow(&text[b.span.clone()]),
        None => found.iter().any(|b| flow(&text[b.span.clone()])),
    };
    if !written_so {
        return None;
    }
    // The key as mtrack writes it, quoted where it has to be.
    let empty = written_part(key, &serde_json::Value::Array(Vec::new()))?;
    let head = empty.trim_end().strip_suffix("[]")?;
    let items = items
        .iter()
        .map(serde_json::to_string)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    Some(commented(
        text,
        key,
        format!("{head}[{}]\n", items.join(", ")),
    ))
}

/// `written`, the part `key` of `text` written anew, with the comment that
/// ends the part's line, when both are one line: a value changed in place
/// keeps what was said beside it (`current_venue: Hall  # tonight`).
fn commented(text: &str, key: &str, written: String) -> String {
    let one_line = |s: &str| s.trim_end_matches('\n').lines().count() == 1;
    let Some(block) = blocks(text).into_iter().find(|b| b.key == key) else {
        return written;
    };
    let was = &text[block.span];
    if !one_line(was) || !one_line(&written) {
        return written;
    }
    match trailing_comment(was.trim_end_matches(['\n', '\r'])) {
        Some(comment) => format!("{}{comment}\n", written.trim_end_matches('\n')),
        None => written,
    }
}

/// The comment that ends a line of YAML, with the spaces before it: from
/// the first `#` after a space outside quotes.
fn trailing_comment(line: &str) -> Option<&str> {
    let (mut single, mut double, mut after_space) = (false, false, false);
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '\\' if double => {
                chars.next();
            }
            '#' if !single && !double && after_space => {
                let start = line[..i].trim_end_matches([' ', '\t']).len();
                return Some(&line[start..]);
            }
            _ => {}
        }
        after_space = c == ' ' || c == '\t';
    }
    None
}

/// `key: value` written as mtrack writes YAML, the keys of its maps that are
/// null left out: an option not set is not written.
fn written_part(key: &str, value: &serde_json::Value) -> Option<String> {
    fn pruned(value: &serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::Object(fields) => serde_json::Value::Object(
                fields
                    .iter()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, v)| (k.clone(), pruned(v)))
                    .collect(),
            ),
            serde_json::Value::Array(items) => {
                serde_json::Value::Array(items.iter().map(pruned).collect())
            }
            other => other.clone(),
        }
    }
    yaml(&std::collections::BTreeMap::from([(key, pruned(value))])).ok()
}

/// How many lines start from `from` up to `to`, both line starts.
fn lines_between(text: &str, from: usize, to: usize) -> usize {
    text[from..to].matches('\n').count()
}

/// The start of the line `n` lines above the line starting at `at`.
fn lines_back(text: &str, at: usize, n: usize) -> usize {
    let mut at = at;
    for _ in 0..n {
        if at == 0 {
            break;
        }
        at = text[..at - 1].rfind('\n').map_or(0, |i| i + 1);
    }
    at
}

/// The start of the line `n` lines below the line starting at `at`.
fn lines_on(text: &str, at: usize, n: usize) -> usize {
    let mut at = at;
    for _ in 0..n {
        match text[at..].find('\n') {
            Some(i) => at += i + 1,
            None => return text.len(),
        }
    }
    at
}

/// Why a part of a config file could not be set ([`set_whole`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PartError {
    /// The file does not read as its kind of config.
    Unreadable(String),
    /// It would not read with the part made that value.
    NotASetting(String),
    /// The part could not be written.
    Unwritable(String),
    /// What was written does not read back as the config meant.
    NotAsMeant,
}

/// What [`set_whole`] did: the text it made, and what puts it back (the
/// part's value as it was, when it was written; its text as written; the
/// part after it, when it was taken out).
pub(super) struct PartSet {
    pub(super) text: String,
    pub(super) old: Option<serde_json::Value>,
    pub(super) old_text: Option<String>,
    pub(super) next: Option<String>,
    pub(super) gap: Option<usize>,
}

/// `text` read as a config of type `T`, as mtrack reads one, unchecked.
pub(super) fn read_as<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, String> {
    ::config::Config::builder()
        .add_source(::config::File::from_str(text, ::config::FileFormat::Yaml))
        .build()
        .and_then(|c| c.try_deserialize::<T>())
        .map_err(|e| e.to_string())
}

/// The part `key` of `text`, a config of type `T`, made `value` (as its
/// YAML reads, JSON here) and written whole, or taken out (`None`): `given`
/// is its text as an inverse puts it back, and `before` the part an inverse
/// puts it back before. Refused when the config would not read with it, or
/// when what is written does not read back as the config it means, the rest
/// of it as it was. A file whose last line has no line break is edited as
/// though it had one, and given back without it.
pub(super) fn set_whole<T: Serialize + serde::de::DeserializeOwned>(
    text: &str,
    key: &str,
    value: Option<&serde_json::Value>,
    given: Option<&String>,
    before: Option<&str>,
    gap: Option<usize>,
) -> Result<PartSet, PartError> {
    let unended = !text.is_empty() && !text.ends_with('\n');
    let edited = if unended {
        format!("{text}\n")
    } else {
        text.to_string()
    };
    let was: T = read_as(text).map_err(PartError::Unreadable)?;
    let mut meant = serde_json::to_value(&was).map_err(|e| PartError::Unwritable(e.to_string()))?;
    let old = meant.get(key).cloned();
    if let Some(fields) = meant.as_object_mut() {
        match value {
            Some(value) => fields.insert(key.to_string(), value.clone()),
            None => fields.remove(key),
        };
    }
    let meant: T =
        serde_json::from_value(meant).map_err(|e| PartError::NotASetting(e.to_string()))?;
    let want = serde_json::to_value(&meant).map_err(|e| PartError::Unwritable(e.to_string()))?;
    let blocks = match (value, given) {
        (None, _) => vec![None],
        (Some(_), Some(given)) => vec![Some(given.clone())],
        // Brought from what is written, key by key, so that only what
        // changed changes; else written anew, its unset options left out, as
        // a part brought key by key leaves them out; with them, when that
        // does not read back as meant (a null that says what its absence
        // does not).
        (Some(value), None) => {
            let whole = yaml(&std::collections::BTreeMap::from([(key, value)]))
                .map_err(PartError::Unwritable)?;
            old.as_ref()
                .and_then(|old| part_brought(&edited, key, old, value))
                .into_iter()
                .chain(written_part(key, value))
                .chain([whole])
                .map(Some)
                .collect()
        }
    };
    for block in blocks {
        let mut tried = edited.clone();
        let (old_text, next, next_gap) = set_part(&mut tried, key, block, before, gap);
        let got = read_as::<T>(&tried)
            .ok()
            .and_then(|after| serde_json::to_value(after).ok());
        if got.as_ref() != Some(&want) {
            continue;
        }
        if unended && tried.ends_with('\n') {
            tried.pop();
        }
        return Ok(PartSet {
            text: tried,
            // As it was written, when it was: what is not there reads as its
            // default, which taking it out gives back.
            old: old_text.as_ref().and(old),
            old_text,
            next,
            gap: next_gap,
        });
    }
    Err(PartError::NotAsMeant)
}

/// A new file that says `value`, as mtrack writes one: what a service that
/// makes one where there was none writes. Refused when it does not read back
/// as `value`.
pub(super) fn whole_file<T: Serialize + serde::de::DeserializeOwned>(
    value: &T,
) -> Result<String, PartError> {
    let text =
        crate::util::to_yaml_string(value).map_err(|e| PartError::Unwritable(e.to_string()))?;
    let text = text.strip_prefix("---\n").unwrap_or(&text);
    let text = if text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    };
    let back: T = read_as(&text).map_err(PartError::Unreadable)?;
    let json = |v: &T| serde_json::to_value(v).map_err(|e| PartError::Unwritable(e.to_string()));
    if json(&back)? != json(value)? {
        return Err(PartError::NotAsMeant);
    }
    Ok(text)
}

/// What `whole` (a config of type `T`, as JSON) has for `key` when its file
/// does not write it.
pub(super) fn default_of<T: Serialize + serde::de::DeserializeOwned>(
    whole: &serde_json::Value,
    key: &str,
) -> serde_json::Value {
    let mut without = whole.clone();
    if let Some(fields) = without.as_object_mut() {
        fields.remove(key);
    }
    serde_json::from_value::<T>(without)
        .ok()
        .and_then(|read| serde_json::to_value(read).ok())
        .and_then(|read| read.get(key).cloned())
        .unwrap_or(serde_json::Value::Null)
}

/// `text`, a config of type `T`, brought to say `to` part by part: each
/// part that differs set by `set` (the text, the part's key, its value, none
/// to take it out, and, for a map written a key a line, the part as it is
/// with only its changed keys changed). A part made what it reads as when it
/// is not written is taken out. Each part is set key by key when that reads
/// back as meant, and written anew when not (a key the file spells another
/// way). Refused when the result does not read as `to`.
pub(super) fn bring_parts<T: Serialize + serde::de::DeserializeOwned, E>(
    text: &str,
    to: &T,
    set: impl Fn(&mut String, &str, Option<serde_json::Value>, Option<String>) -> Result<(), E>,
    error: impl Fn(PartError) -> E,
) -> Result<String, E> {
    let json =
        |v: &T| serde_json::to_value(v).map_err(|e| error(PartError::Unwritable(e.to_string())));
    let read = |text: &str| read_as::<T>(text).map_err(|e| error(PartError::Unreadable(e)));
    let mut text = text.to_string();
    let was = json(&read(&text)?)?;
    let want = json(to)?;
    let none = serde_json::Map::new();
    let (was, wanted) = (
        was.as_object().unwrap_or(&none),
        want.as_object().unwrap_or(&none),
    );
    let mut keys: Vec<&String> = was.keys().chain(wanted.keys()).collect();
    keys.sort();
    keys.dedup();
    for key in keys {
        if key == "kind" || was.get(key) == wanted.get(key) {
            continue;
        }
        let value = match wanted.get(key).filter(|v| !v.is_null()).cloned() {
            // What it reads as unwritten is taken out, not written.
            Some(value) if value == default_of::<T>(&want, key) => None,
            value => value,
        };
        let given = value
            .as_ref()
            .and_then(|value| part_brought(&text, key, was.get(key)?, value));
        let mut tried = text.clone();
        match given.map(|given| set(&mut tried, key, value.clone(), Some(given))) {
            Some(Ok(())) => text = tried,
            _ => set(&mut text, key, value, None)?,
        }
    }
    if json(&read(&text)?)? != want {
        return Err(error(PartError::NotAsMeant));
    }
    Ok(text)
}

/// A step that brings a list towards another ([`list_steps`]): at a place
/// in the list as it is when the step is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// The entry at this place taken out.
    Remove(usize),
    /// The new list's entry `.1` put in at this place.
    Insert(usize, usize),
    /// The entry at this place made the new list's entry `.1`.
    Replace(usize, usize),
}

/// The steps that bring the list `from` to `to`, in the order they are
/// taken: the entries the two have in common, in order, are kept (the
/// longest such run), and of the rest an entry taken out where another is
/// put in is changed in place, so that what was written above it stays.
pub(super) fn list_steps<T: PartialEq>(from: &[T], to: &[T]) -> Vec<Step> {
    let (n, m) = (from.len(), to.len());
    // The longest common run from each pair of places onward.
    let mut common = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            common[i][j] = if from[i] == to[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }
    let mut steps = Vec::new();
    let (mut i, mut j, mut at) = (0, 0, 0);
    while i < n || j < m {
        if i < n && j < m && from[i] == to[j] {
            (i, j, at) = (i + 1, j + 1, at + 1);
        } else if i < n && j < m && common[i + 1][j + 1] == common[i][j] {
            // Neither kept: the one changed into the other.
            steps.push(Step::Replace(at, j));
            (i, j, at) = (i + 1, j + 1, at + 1);
        } else if j < m && (i == n || common[i][j + 1] >= common[i + 1][j]) {
            steps.push(Step::Insert(at, j));
            (j, at) = (j + 1, at + 1);
        } else {
            steps.push(Step::Remove(at));
            i += 1;
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_changed_in_place_keeps_the_comment_beside_it() {
        let text = "a: 1  # one\nb: 'x # y'\nc: \"p\\\" # q\"  # quoted\nd: 2\n";
        let was = serde_json::json!({"a": 1, "b": "x # y", "c": "p\" # q", "d": 2});
        let want = serde_json::json!({"a": 3, "b": "z", "c": "r", "d": 4});
        let (was, want) = (was.as_object().unwrap(), want.as_object().unwrap());
        assert_eq!(
            brought(text, was, want).unwrap(),
            "a: 3  # one\nb: z\nc: r  # quoted\nd: 4\n"
        );
        assert_eq!(trailing_comment("url: http://x#y"), None);
        assert_eq!(trailing_comment("k: v\t# c"), Some("\t# c"));
    }

    #[test]
    fn taking_out_the_last_part_leaves_the_comment_indented_in_the_one_above() {
        // The indented comment is the part above's (its last line), as
        // `blocks` reads it: taking out the part after it panicked
        // (start > end) or took the comment with it.
        let mut text = "songs: songs\nmidi:\n  device: x\n  # the port\ntempo: 120\n".to_string();
        let (old, next, _) = set_part(&mut text, "tempo", None, None, None);
        assert_eq!(old.as_deref(), Some("tempo: 120\n"));
        assert_eq!(next, None);
        assert_eq!(text, "songs: songs\nmidi:\n  device: x\n  # the port\n");
    }

    #[test]
    fn a_comment_at_the_margin_above_a_part_goes_with_it() {
        let mut text = "songs: songs\n# the tempo\ntempo: 120\n".to_string();
        let (old, _, _) = set_part(&mut text, "tempo", None, None, None);
        assert_eq!(old.as_deref(), Some("# the tempo\ntempo: 120\n"));
        assert_eq!(text, "songs: songs\n");
    }

    /// `from` with `steps` taken.
    fn take<T: Clone>(from: &[T], to: &[T], steps: &[Step]) -> Vec<T> {
        let mut list = from.to_vec();
        for step in steps {
            match *step {
                Step::Remove(at) => {
                    list.remove(at);
                }
                Step::Insert(at, j) => list.insert(at, to[j].clone()),
                Step::Replace(at, j) => list[at] = to[j].clone(),
            }
        }
        list
    }

    #[test]
    fn a_lists_steps_bring_it_to_the_other_keeping_what_they_share() {
        let cases: [(&[char], &[char]); 8] = [
            (&[], &[]),
            (&['a', 'b'], &['a', 'b']),
            (&[], &['a', 'b']),
            (&['a', 'b'], &[]),
            (&['a', 'b', 'c'], &['a', 'x', 'c']),
            (&['a', 'b', 'c'], &['c', 'a', 'b']),
            (&['a', 'b', 'c', 'd'], &['b', 'd', 'e']),
            (&['a', 'b'], &['b', 'a']),
        ];
        for (from, to) in cases {
            let steps = list_steps(from, to);
            assert_eq!(take(from, to, &steps), to, "{from:?} to {to:?}: {steps:?}");
        }
        // One changed in place is a change, not a removal and a putting in.
        assert_eq!(
            list_steps(&['a', 'b', 'c'], &['a', 'x', 'c']),
            [Step::Replace(1, 1)]
        );
        // What they share is not touched.
        assert_eq!(
            list_steps(&['a', 'b', 'c'], &['c', 'a', 'b']),
            [Step::Insert(0, 0), Step::Remove(3)]
        );
    }
}
