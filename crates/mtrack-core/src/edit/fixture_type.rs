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
//! A fixture type's operations (a `.fixture` file, or a type in a `.light`):
//! the type renamed; its movement limits or its strobe curve set or taken
//! out; and the whole file put, as its text puts it. A GDTF fixture's
//! record is edited by these too: the fixture page's settings are its name,
//! its movement limits and its strobe curve ([`settings`]).
//!
//! Each works on the file's text and changes only what it is about: the
//! name in its quotes, or the one statement, replaced where it is written,
//! removed (with its line, when it had the line to itself) or added on a
//! line of its own before the declaration's closing brace. The leading
//! comments, the archive path as written, the file's other types and any
//! statement the operation does not name stay byte for byte.
//!
//! Each answers its inverse, which carries what it replaced or took out as
//! it was written and where, so that, applied to the result, it gives back
//! the text it was applied to. Each checks that the file reads back as the
//! type it meant, its other types as they were, and refuses, leaving the
//! text as it was, when it would not. [`checked`] says whether the loader
//! would take the file.

use std::collections::{BTreeMap, HashMap};

use pest::Parser;
use pest::iterators::Pair;
use serde::{Deserialize, Serialize};

use crate::lighting::files::{self, Kind};
use crate::lighting::parser::grammar::{LightingParser, Rule};
use crate::lighting::parser::parse_fixture_types;
use crate::lighting::parser::utils::items;
use crate::lighting::types::{FixtureType, MovementLimits, StrobeCurve};
use crate::lighting::venue_rows::{ChannelProblem, ChannelRow, channel_row_problems};

use super::Operation;

/// A fixture type's operations, by name.
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "fixture_type.rename",
        area: "fixture_type",
    },
    Operation {
        name: "fixture_type.set_movement",
        area: "fixture_type",
    },
    Operation {
        name: "fixture_type.set_strobe_curve",
        area: "fixture_type",
    },
    Operation {
        name: "fixture_type.set_file",
        area: "fixture_type",
    },
];

/// One edit of a fixture type file.
///
/// In each `set_` operation `value` is what the statement becomes, `None`
/// to take it out. `text` and `at` are an inverse's: with `at`, `text` is
/// spliced in at that byte (or, with no `value`, cut out from there), as it
/// was written; with no `at`, `text` replaces the statement as written.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum FixtureTypeOp {
    /// The type `from` named `to`, in its declaration.
    Rename { from: String, to: String },
    /// The type's movement limits (a mover's speed limits); both unset
    /// takes the block out.
    SetMovement {
        fixture_type: String,
        value: Option<MovementLimits>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<usize>,
    },
    /// The type's strobe curve; `None` is automatic.
    SetStrobeCurve {
        fixture_type: String,
        value: Option<StrobeCurve>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<usize>,
    },
    /// The whole file, as a text editor saves it.
    SetFile { text: String },
}

impl FixtureTypeOp {
    /// Its name, as [`OPERATIONS`] lists it.
    pub fn name(&self) -> &'static str {
        match self {
            FixtureTypeOp::Rename { .. } => "fixture_type.rename",
            FixtureTypeOp::SetMovement { .. } => "fixture_type.set_movement",
            FixtureTypeOp::SetStrobeCurve { .. } => "fixture_type.set_strobe_curve",
            FixtureTypeOp::SetFile { .. } => "fixture_type.set_file",
        }
    }
}

/// What applying an operation did.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    /// The operation that takes it back, applied to the text as it now is.
    pub inverse: FixtureTypeOp,
}

/// Why an operation could not be applied. The text is left as it was.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpError {
    #[error("the file does not read as fixture types: {0}")]
    Unreadable(String),
    #[error("the file declares no fixture type \"{0}\"")]
    NoType(String),
    #[error("the file already declares a fixture type \"{0}\"")]
    Taken(String),
    /// A value no file could say: what is wrong with it.
    #[error("{0}")]
    Invalid(String),
    /// The declaration is not written in a way the edit can place it in.
    #[error("fixture type \"{0}\" cannot be edited in place: {1}")]
    Unplaceable(String, String),
    #[error("the edited fixture type \"{0}\" would not read back as meant; nothing was changed")]
    NotAsMeant(String),
    /// The whole file put is not one mtrack would take.
    #[error("{}", .0.join("; "))]
    Unchecked(Vec<String>),
}

/// Applies `op` to `text`, a fixture type file, and answers its inverse.
/// `text` is left as it was when the operation is refused.
pub fn apply(text: &mut String, op: &FixtureTypeOp) -> Result<Applied, OpError> {
    let (done, inverse) = match op {
        FixtureTypeOp::Rename { from, to } => {
            plain("name", to)?;
            let mut types = read(text)?;
            let mut meant = types
                .remove(from)
                .ok_or_else(|| OpError::NoType(from.clone()))?;
            if from != to && types.contains_key(to) {
                return Err(OpError::Taken(to.clone()));
            }
            meant.set_name(to.clone());
            let declaration = declaration(text, from)?;
            let span = declaration.name;
            let mut done = text.clone();
            done.replace_range(span.0..span.1, &format!("\"{to}\""));
            (
                read_back(text, &done, Some(from), &meant)?,
                FixtureTypeOp::Rename {
                    from: to.clone(),
                    to: from.clone(),
                },
            )
        }
        FixtureTypeOp::SetMovement {
            fixture_type,
            value,
            text: given,
            at,
        } => {
            let limits = value.unwrap_or_default();
            for (what, speed) in [
                ("max pan speed", limits.max_pan_speed),
                ("max tilt speed", limits.max_tilt_speed),
            ] {
                if speed.is_some_and(|v| !v.is_finite() || v <= 0.0) {
                    return Err(OpError::Invalid(format!(
                        "the {what} must be a positive number of deg/s"
                    )));
                }
            }
            let mut meant = type_in(text, fixture_type)?;
            let old = *meant.movement();
            meant.set_movement(limits);
            let wanted = movement_text(&limits);
            let set = set_statement(
                text,
                fixture_type,
                Rule::movement_block,
                wanted,
                value.is_some(),
                given.as_deref(),
                *at,
            )?;
            let done = read_back(text, &set.text, None, &meant)?;
            (
                done,
                FixtureTypeOp::SetMovement {
                    fixture_type: fixture_type.clone(),
                    value: set.undo.puts_back.then_some(old),
                    text: Some(set.undo.text),
                    at: set.undo.at,
                },
            )
        }
        FixtureTypeOp::SetStrobeCurve {
            fixture_type,
            value,
            text: given,
            at,
        } => {
            let mut meant = type_in(text, fixture_type)?;
            let old = meant.strobe_curve();
            meant.set_strobe_curve(*value);
            let wanted = value.map(|c| format!("strobe_curve: {}", c.keyword()));
            let set = set_statement(
                text,
                fixture_type,
                Rule::strobe_curve,
                wanted,
                value.is_some(),
                given.as_deref(),
                *at,
            )?;
            let done = read_back(text, &set.text, None, &meant)?;
            (
                done,
                FixtureTypeOp::SetStrobeCurve {
                    fixture_type: fixture_type.clone(),
                    value: old.filter(|_| set.undo.puts_back),
                    text: Some(set.undo.text),
                    at: set.undo.at,
                },
            )
        }
        FixtureTypeOp::SetFile { text: new } => {
            checked(new).map_err(OpError::Unchecked)?;
            (new.clone(), FixtureTypeOp::SetFile { text: text.clone() })
        }
    };
    *text = done;
    Ok(Applied { inverse })
}

/// What the fixture page's settings form owns in a GDTF fixture's record.
#[derive(Clone, Debug, PartialEq)]
pub struct FixtureSettings {
    /// The type's name: what venue fixture lines and shows call it.
    pub name: String,
    /// Movement limits; both `None` takes the block out.
    pub movement: MovementLimits,
    /// The strobe curve; `None` (automatic) takes the statement out.
    pub strobe_curve: Option<StrobeCurve>,
}

/// `text`, a GDTF fixture's record, brought to say `settings` for the type
/// `current`, by this module's operations: its movement limits, its strobe
/// curve and its name, each set where it is written when it differs.
/// Refused for a type that is not GDTF-sourced, which is edited as text,
/// and when the result does not read back as the settings.
pub fn settings(text: &str, current: &str, settings: &FixtureSettings) -> Result<String, OpError> {
    let was = type_in(text, current)?;
    if was.source().is_none() {
        return Err(OpError::Invalid(format!(
            "fixture type \"{current}\" is not GDTF-sourced; edit it as text"
        )));
    }
    let mut out = text.to_string();
    if *was.movement() != settings.movement {
        apply(
            &mut out,
            &FixtureTypeOp::SetMovement {
                fixture_type: current.to_string(),
                value: (!settings.movement.is_empty()).then_some(settings.movement),
                text: None,
                at: None,
            },
        )?;
    }
    if was.strobe_curve() != settings.strobe_curve {
        apply(
            &mut out,
            &FixtureTypeOp::SetStrobeCurve {
                fixture_type: current.to_string(),
                value: settings.strobe_curve,
                text: None,
                at: None,
            },
        )?;
    }
    if settings.name != current {
        apply(
            &mut out,
            &FixtureTypeOp::Rename {
                from: current.to_string(),
                to: settings.name.clone(),
            },
        )?;
    }
    Ok(out)
}

/// The settings a file holds for a GDTF fixture: what the form starts from.
/// `None` for a type the file does not declare, or one not GDTF-sourced.
pub fn current_settings(text: &str, name: &str) -> Option<FixtureSettings> {
    let fixture_type = read(text).ok()?.remove(name)?;
    fixture_type.source()?;
    Some(FixtureSettings {
        name: name.to_string(),
        movement: *fixture_type.movement(),
        strobe_curve: fixture_type.strobe_curve(),
    })
}

/// A fixture type as the web UI's channel-map form gives it: its channels
/// by offset, and the three strobe numbers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChannelMap {
    pub channels: BTreeMap<String, u32>,
    #[serde(default)]
    pub max_strobe_frequency: Option<f64>,
    #[serde(default)]
    pub min_strobe_frequency: Option<f64>,
    #[serde(default)]
    pub strobe_dmx_offset: Option<u32>,
}

/// The file of the type `name` the channel-map form `form` says, as mtrack
/// writes one: the form saves only a type it can say all of
/// ([`form_expresses`]), so the whole file is what it says. Refused, with
/// the editor's own reason, for a row it would mark, and when the file
/// does not read back as the form.
pub fn channel_map_file(name: &str, form: &ChannelMap) -> Result<String, OpError> {
    plain("name", name)?;
    let mut entries: Vec<(&String, &u32)> = form.channels.iter().collect();
    entries.sort_by_key(|(_, offset)| **offset);
    let rows: Vec<_> = entries
        .iter()
        .map(|(channel, offset)| ChannelRow {
            name: channel.to_string(),
            offset: Some(f64::from(**offset)),
        })
        .collect();
    if let Some(found) = channel_row_problems(&rows).first() {
        let channel = &rows[found.row as usize].name;
        return Err(OpError::Invalid(match found.problems[0] {
            ChannelProblem::NoName => "A channel has no name".to_string(),
            ChannelProblem::DuplicateName => format!("Channel '{channel}' listed more than once"),
            ChannelProblem::BadOffset => {
                format!("Channel '{channel}' offset must be from 1 to 65535")
            }
        }));
    }
    let mut text = format!("fixture_type \"{name}\" {{\n");
    text.push_str(&format!("  channels: {}\n", form.channels.len()));
    text.push_str("  channel_map: {\n");
    for (i, (channel, offset)) in entries.iter().enumerate() {
        let comma = if i + 1 < entries.len() { "," } else { "" };
        text.push_str(&format!("    \"{channel}\": {offset}{comma}\n"));
    }
    text.push_str("  }\n");
    if let Some(v) = form.max_strobe_frequency {
        text.push_str(&format!("  max_strobe_frequency: {v}\n"));
    }
    if let Some(v) = form.min_strobe_frequency {
        text.push_str(&format!("  min_strobe_frequency: {v}\n"));
    }
    if let Some(v) = form.strobe_dmx_offset {
        text.push_str(&format!("  strobe_dmx_offset: {v}\n"));
    }
    text.push_str("}\n");
    let types = read(&text).map_err(|_| OpError::NotAsMeant(name.to_string()))?;
    let read = types
        .get(name)
        .ok_or_else(|| OpError::NotAsMeant(name.to_string()))?;
    let offsets: BTreeMap<String, u32> = read
        .channels()
        .iter()
        .map(|(channel, offset)| (channel.to_string(), u32::from(*offset)))
        .collect();
    if types.len() != 1 || offsets != form.channels || !form_expresses(&text, name) {
        return Err(OpError::NotAsMeant(name.to_string()));
    }
    Ok(text)
}

/// The record mtrack writes for a GDTF fixture: its name and archive, and
/// where it came from in a comment. The type is the whole archive: every
/// venue fixture of it states its own mode, so the record names none.
/// Movement limits and a strobe curve are set on it by [`settings`].
/// Refused when it does not read back as that type of that archive.
pub fn record(
    type_name: &str,
    archive: &str,
    archive_file_name: &str,
    gdtf_name: &str,
    manufacturer: &str,
) -> Result<String, OpError> {
    plain("name", type_name)?;
    plain("archive path", archive)?;
    let comment = |s: &str| s.replace(['\n', '\r'], " ");
    let text = format!(
        "# Imported from {} (\"{}\" by {}).\n\
         # Written and kept by mtrack: channels come from the GDTF; this file\n\
         # carries the fixture's name and movement limits.\n\
         fixture_type \"{type_name}\"\n  from gdtf(\"{archive}\")\n{{\n}}\n",
        comment(archive_file_name),
        comment(gdtf_name),
        comment(manufacturer),
    );
    let types = read(&text).map_err(|_| OpError::NotAsMeant(type_name.to_string()))?;
    let reads_back = types.len() == 1
        && types
            .get(type_name)
            .and_then(FixtureType::source)
            .is_some_and(|source| source.path == archive);
    if !reads_back {
        return Err(OpError::NotAsMeant(type_name.to_string()));
    }
    Ok(text)
}

/// `text` put as the whole file of the fixture type `name`, as a text
/// editor saves it: the text, when mtrack would take it ([`checked`]) and
/// it is a file of that one type and nothing else, as a type mtrack edits
/// must be ([`files::alone`]); else what is wrong with it.
pub fn put(text: &str, name: &str) -> Result<String, Vec<String>> {
    let types = checked(text)?;
    files::alone(Kind::FixtureType, name, text).map_err(|e| vec![e])?;
    debug_assert!(types.contains_key(name));
    Ok(text.to_string())
}

/// `text` read as a fixture type file, as the loader reads one, unchecked:
/// its types by name.
pub fn read(text: &str) -> Result<HashMap<String, FixtureType>, OpError> {
    parse_fixture_types(text).map_err(|e| OpError::Unreadable(e.to_string()))
}

/// The fixture types `text` declares, when the loader would take them.
/// What is wrong with it, when it would not.
pub fn checked(text: &str) -> Result<HashMap<String, FixtureType>, Vec<String>> {
    parse_fixture_types(text).map_err(|e| vec![format!("Invalid fixture type DSL: {e}")])
}

/// Whether a fixture type needs a `.fixture` file: rich channels or a GDTF
/// source, which a `.light` cannot hold (the loader skips such a type in
/// one).
pub fn needs_fixture_file(fixture_type: &FixtureType) -> bool {
    fixture_type.uses_rich_channels() || fixture_type.source().is_some()
}

/// Whether the web UI's channel-map form can say everything `text`, a
/// fixture type file, says about the type `name`, so that a form save loses
/// nothing:
/// - the file holds that one type and nothing else, and no comment (by the
///   grammar's comment rule, [`crate::lighting::parser::document::has_comment`]);
/// - the type is its channel map and the three strobe numbers alone: no
///   rich channel, GDTF source, movement limits, strobe curve, special
///   cases or anything else the form does not carry;
/// - each of those at most once, no channel twice in the map, and a
///   `channels` count, if any, that is the map's.
///
/// The one rule for which editor a type opens in, and for whether a form
/// save of it is taken.
pub fn form_expresses(text: &str, name: &str) -> bool {
    use crate::lighting::files::{Contents, Editable};
    let alone = Contents::parse(Kind::FixtureType, text)
        .ok()
        .and_then(|contents| contents.alone(name))
        == Some(Editable::Editable);
    if !alone {
        return false;
    }
    let Ok(pairs) = LightingParser::parse(Rule::file, text) else {
        return false;
    };
    if crate::lighting::parser::document::has_comment(text, pairs.clone()) {
        return false;
    }
    let Some(declaration) = items(pairs)
        .filter(|p| p.as_rule() == Rule::fixture_type)
        .find(|p| declared_name(p).as_deref() == Some(name))
    else {
        return false;
    };
    let mut fields = Vec::new();
    for child in declaration.into_inner() {
        match child.as_rule() {
            Rule::fixture_type_name => {}
            Rule::fixture_type_content => fields.extend(child.into_inner()),
            // A GDTF source, or anything else the form does not write.
            _ => return false,
        }
    }
    // What the form writes, each at most once.
    let mut seen = std::collections::HashSet::new();
    let mut count: Option<f64> = None;
    let mut keys: Vec<String> = Vec::new();
    for field in fields {
        let rule = field.as_rule();
        let known = matches!(
            rule,
            Rule::channels
                | Rule::channel_map
                | Rule::max_strobe_frequency
                | Rule::min_strobe_frequency
                | Rule::strobe_dmx_offset
        );
        if !known || !seen.insert(rule) {
            return false;
        }
        match rule {
            Rule::channels => {
                count = field
                    .into_inner()
                    .next()
                    .and_then(|n| n.as_str().trim().parse().ok());
                if count.is_none() {
                    return false;
                }
            }
            Rule::channel_map => {
                for mapping in field.into_inner().flat_map(|list| list.into_inner()) {
                    if let Some(key) = mapping
                        .into_inner()
                        .find(|p| p.as_rule() == Rule::channel_name)
                    {
                        keys.push(key.as_str().trim().to_string());
                    }
                }
            }
            _ => {}
        }
    }
    let distinct: std::collections::HashSet<&String> = keys.iter().collect();
    distinct.len() == keys.len() && count.is_none_or(|n| n == keys.len() as f64)
}

/// A name or path a file says in quotes: not empty, and no quote or line
/// break, which would end it early.
fn plain(what: &str, text: &str) -> Result<(), OpError> {
    if text.is_empty() || text.contains('"') || text.contains('\n') || text.contains('\r') {
        Err(OpError::Invalid(format!(
            "the {what} must be non-empty and hold no quote or line break"
        )))
    } else {
        Ok(())
    }
}

fn declared_name(declaration: &Pair<'_, Rule>) -> Option<String> {
    declaration
        .clone()
        .into_inner()
        .find(|c| c.as_rule() == Rule::fixture_type_name)
        .map(|n| n.as_str().trim_matches('"').to_string())
}

/// Where a declaration's parts are written, in bytes.
struct Declaration {
    /// The name, with its quotes.
    name: (usize, usize),
    /// Just past the closing brace.
    end: usize,
    /// Each body statement this module edits, by its rule.
    statements: Vec<(Rule, (usize, usize))>,
}

/// The declaration of the type `name` in `text`: the last, as the loader
/// keeps the last of a name declared twice.
fn declaration(text: &str, name: &str) -> Result<Declaration, OpError> {
    let pairs =
        LightingParser::parse(Rule::file, text).map_err(|e| OpError::Unreadable(e.to_string()))?;
    let found = items(pairs)
        .filter(|p| p.as_rule() == Rule::fixture_type)
        .filter(|p| declared_name(p).as_deref() == Some(name))
        .last()
        .ok_or_else(|| OpError::NoType(name.to_string()))?;
    let end = found.as_span().end();
    let mut declaration = Declaration {
        name: (0, 0),
        end,
        statements: Vec::new(),
    };
    for child in found.into_inner() {
        match child.as_rule() {
            Rule::fixture_type_name => {
                declaration.name = (child.as_span().start(), child.as_span().end());
            }
            Rule::fixture_type_content => {
                for statement in child.into_inner() {
                    if matches!(
                        statement.as_rule(),
                        Rule::movement_block | Rule::strobe_curve
                    ) {
                        let span = statement.as_span();
                        declaration
                            .statements
                            .push((statement.as_rule(), (span.start(), span.end())));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(declaration)
}

/// The type `name` as `text` declares it.
fn type_in(text: &str, name: &str) -> Result<FixtureType, OpError> {
    read(text)?
        .remove(name)
        .ok_or_else(|| OpError::NoType(name.to_string()))
}

/// `after`, when it reads back as `meant` for its type and as `before` for
/// the file's every other type (`was`: the name `meant` had before).
fn read_back(
    before: &str,
    after: &str,
    was: Option<&str>,
    meant: &FixtureType,
) -> Result<String, OpError> {
    let not_as_meant = || OpError::NotAsMeant(meant.name().to_string());
    let mut then = read(before)?;
    let mut now = parse_fixture_types(after).map_err(|_| not_as_meant())?;
    if now.remove(meant.name()).as_ref() != Some(meant) {
        return Err(not_as_meant());
    }
    then.remove(was.unwrap_or(meant.name()));
    if now != then {
        return Err(not_as_meant());
    }
    Ok(after.to_string())
}

/// The splice that takes an edit back: `text` put at `at` (or, with no
/// `at`, over the statement as it is now).
struct Undo {
    text: String,
    at: Option<usize>,
    /// Whether taking the edit back puts a statement back, not takes one
    /// out.
    puts_back: bool,
}

struct Set {
    text: String,
    undo: Undo,
}

/// `text` with the statement `rule` of the type `name` made `wanted`, or
/// taken out (`None`); or, an inverse's, `given` spliced in at `at` (cut
/// out from there, when `wanted` is `None`) or over the statement.
fn set_statement(
    text: &str,
    name: &str,
    rule: Rule,
    wanted: Option<String>,
    puts: bool,
    given: Option<&str>,
    at: Option<usize>,
) -> Result<Set, OpError> {
    let declaration = declaration(text, name)?;
    let statement = declaration
        .statements
        .iter()
        .find(|(r, _)| *r == rule)
        .map(|(_, span)| *span);
    let unplaceable = |why: &str| OpError::Unplaceable(name.to_string(), why.to_string());
    let mut out = text.to_string();
    let undo = match (given, at) {
        // An exact splice: in, or out.
        (Some(given), Some(at)) => {
            if at > text.len() || !text.is_char_boundary(at) {
                return Err(unplaceable("the place to splice at is not in the file"));
            }
            if puts {
                out.insert_str(at, given);
                Undo {
                    text: given.to_string(),
                    at: Some(at),
                    puts_back: false,
                }
            } else {
                if !text[at..].starts_with(given) {
                    return Err(unplaceable("what to take out is not written there"));
                }
                out.replace_range(at..at + given.len(), "");
                Undo {
                    text: given.to_string(),
                    at: Some(at),
                    puts_back: true,
                }
            }
        }
        _ => match (
            statement,
            wanted.filter(|_| puts).or(given.map(str::to_string)),
        ) {
            // Set, or, an inverse's, put back as it was written.
            (Some((start, end)), Some(replacement)) => {
                let replacement = given.map_or(replacement, str::to_string);
                out.replace_range(start..end, &replacement);
                Undo {
                    text: text[start..end].to_string(),
                    at: None,
                    puts_back: true,
                }
            }
            (Some((start, end)), None) => {
                let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
                let line_end = text[end..].find('\n').map_or(text.len(), |i| end + i + 1);
                let alone = text[line_start..start].trim().is_empty()
                    && text[end..line_end].trim().is_empty();
                let (from, to) = if alone {
                    (line_start, line_end)
                } else {
                    (start, end)
                };
                out.replace_range(from..to, "");
                Undo {
                    text: text[from..to].to_string(),
                    at: Some(from),
                    puts_back: true,
                }
            }
            (None, Some(wanted)) => {
                let brace = declaration.end - 1;
                if text.as_bytes().get(brace) != Some(&b'}') {
                    return Err(unplaceable("its closing brace cannot be found"));
                }
                let line_start = text[..brace].rfind('\n').map_or(0, |i| i + 1);
                let (at, added) = if text[line_start..brace].trim().is_empty() {
                    (line_start, format!("  {wanted}\n"))
                } else {
                    (brace, format!("\n  {wanted}\n"))
                };
                out.insert_str(at, &added);
                Undo {
                    text: added,
                    at: Some(at),
                    puts_back: false,
                }
            }
            (None, None) => Undo {
                text: String::new(),
                at: Some(0),
                puts_back: false,
            },
        },
    };
    Ok(Set { text: out, undo })
}

/// `movement { ... }` for the limits set; `None` when none is.
fn movement_text(limits: &MovementLimits) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(v) = limits.max_pan_speed {
        parts.push(format!("max_pan_speed: {}deg/s", number(v)));
    }
    if let Some(v) = limits.max_tilt_speed {
        parts.push(format!("max_tilt_speed: {}deg/s", number(v)));
    }
    (!parts.is_empty()).then(|| format!("movement {{ {} }}", parts.join(" ")))
}

/// A speed as the grammar takes it: digits, a decimal part only when there
/// is one.
fn number(v: f64) -> String {
    if v.fract() == 0.0 && v < 1e15 {
        format!("{}", v as u64)
    } else {
        format!("{v}")
    }
}

#[cfg(test)]
mod tests;
